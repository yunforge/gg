//! AI 笔记生成：命令行由配置模板解析，提示词默认追加为最后一个参数。

use crate::config::AiInvocation;
use crate::i18n::Language;
use crate::utils::debug_log;
use crate::utils::process::{
    Program, isolate_process_group, resolve_program, split_command_line, wait_with_timeout,
};
use anyhow::{Context, Result, anyhow, bail};
use std::borrow::Cow;
use std::fs;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// 提示词占位符，用于把提示词插到参数中间。
const PROMPT_PLACEHOLDER: &str = "{prompt}";

/// 解析命令行时替换 `{prompt}` 的内部哨兵，解析完再还原成参数片段。
const PROMPT_SENTINEL: &str = "\u{1f}GG_PROMPT\u{1f}";

/// 单个 AI 输出流的读取上限。
const MAX_AI_OUTPUT_MIB: u64 = 16;
const MAX_AI_OUTPUT_BYTES: u64 = MAX_AI_OUTPUT_MIB * 1024 * 1024;

/// 错误详情中保留的 stderr 字符数。
const MAX_STDERR_CHARS: usize = 2000;

/// 内置提示词；配置目录下的 `AGENTS.md` 可覆盖它。
const DEFAULT_PROMPT: &str = include_str!("assets/default_prompt.md");

/// AI 笔记生成器：命令行由配置模板解析，提示词默认追加为最后一个参数。
pub struct AiNoteGenerator {
    lang: Language,
    /// `None` 表示不限制生成耗时。
    timeout: Option<Duration>,
    /// `None` 表示 `ai_provider = "none"`。
    spec: Option<String>,
}

impl AiNoteGenerator {
    pub fn from_invocation(
        lang: Language,
        timeout: Option<Duration>,
        invocation: &AiInvocation,
    ) -> Self {
        let spec = match invocation {
            AiInvocation::Disabled => None,
            AiInvocation::Command(spec) => Some(spec.clone()),
        };
        Self {
            lang,
            timeout,
            spec,
        }
    }

    pub fn description(&self) -> String {
        let Some(spec) = &self.spec else {
            return "none".to_string();
        };
        match AiCommand::parse(spec, self.lang) {
            Ok(command) => command.describe(),
            Err(_) => spec.clone(),
        }
    }

    pub fn check_available(&self) -> Result<()> {
        self.resolve().map(|_| ())
    }

    pub fn is_available(&self) -> bool {
        match self.check_available() {
            Ok(()) => true,
            Err(err) => {
                debug_log!("ai::is_available: {err:#}");
                false
            }
        }
    }

    fn resolve(&self) -> Result<AiCommand> {
        let spec = self
            .spec
            .as_deref()
            .ok_or_else(|| anyhow!("{}", self.lang.ai_disabled_generation()))?;
        AiCommand::parse(spec, self.lang).with_context(|| self.lang.ai_resolve_failed(spec))
    }

    /// 提示词模板：配置目录下的 `AGENTS.md`，不存在或为空时用内置默认。
    fn prompt_template(&self) -> Result<String> {
        match crate::config::prompt_path(self.lang) {
            Ok(path) => load_prompt_template(&path, self.lang),
            Err(_) => Ok(DEFAULT_PROMPT.to_string()),
        }
    }

    pub fn generate(&self, command: &str, language: &str) -> Result<String> {
        let ai_command = self.resolve()?;
        debug_log!(
            "ai::generate: 执行 `{}` 生成 `{command}` 的笔记, language={language}, timeout={:?}",
            ai_command.describe(),
            self.timeout
        );
        let prompt = build_prompt(command, language, &self.prompt_template()?);
        let started = Instant::now();
        let mut child = ai_command
            .command_for(&prompt)
            .stdin(Stdio::null())
            // stdout 与 stderr 都用内部管道，避免超时被杀的孙进程占着调用方的管道。
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| self.lang.program_invoke_failed(&ai_command.describe()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| anyhow!("{}", self.lang.ai_pipe_missing("stdout")))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| anyhow!("{}", self.lang.ai_pipe_missing("stderr")))?;

        // 等待退出的同时持续读取，否则输出填满管道缓冲区会死锁。
        let stdout_reader = spawn_reader(stdout);
        let stderr_reader = spawn_reader(stderr);
        let status = match self.timeout {
            Some(timeout) => {
                wait_with_timeout(&mut child, timeout.saturating_sub(started.elapsed()))?
            }
            None => Some(child.wait().context(self.lang.ai_wait_failed())?),
        };
        let Some(status) = status else {
            let seconds = self.timeout.unwrap_or_default().as_secs();
            bail!("{}", self.lang.ai_timeout(seconds));
        };
        let stdout_bytes = receive_reader(stdout_reader, self.timeout, started, self.lang)?;
        let stderr_bytes = receive_reader(stderr_reader, self.timeout, started, self.lang)?;
        if stdout_bytes.len() as u64 > MAX_AI_OUTPUT_BYTES {
            bail!("{}", self.lang.ai_output_too_large(MAX_AI_OUTPUT_MIB));
        }
        let stderr_text = truncate_stderr(String::from_utf8_lossy(&stderr_bytes).trim());
        if !stderr_text.is_empty() {
            debug_log!("ai::generate: stderr: {stderr_text}");
        }
        if !status.success() {
            let code = status
                .code()
                .map(|code| code.to_string())
                .unwrap_or_else(|| "signal".to_string());
            let detail = if stderr_text.is_empty() {
                self.lang.ai_exit_code(&code)
            } else {
                self.lang.ai_exit_code_with_stderr(&code, &stderr_text)
            };
            bail!("{}", self.lang.ai_failed(&detail));
        }
        let content = String::from_utf8(stdout_bytes)
            .map_err(|_| anyhow!("{}", self.lang.ai_output_not_utf8()))?;
        let trimmed = sanitize_generated_note(&content);
        if trimmed.trim().is_empty() {
            bail!("{}", self.lang.ai_empty_output());
        }
        Ok(trimmed)
    }
}

/// 参数模板中的片段：普通文本或提示词占位符。
#[derive(Debug, Clone, PartialEq, Eq)]
enum ArgPart {
    Literal(String),
    Prompt,
}

/// 单个命令行参数的模板，支持参数内嵌多个 `{prompt}`。
#[derive(Debug, Clone, PartialEq, Eq)]
struct ArgTemplate {
    parts: Vec<ArgPart>,
}

impl ArgTemplate {
    fn parse(raw: &str) -> Self {
        let mut parts = Vec::new();
        let mut rest = raw;
        while let Some(index) = rest.find(PROMPT_SENTINEL) {
            if index > 0 {
                parts.push(ArgPart::Literal(rest[..index].to_string()));
            }
            parts.push(ArgPart::Prompt);
            rest = &rest[index + PROMPT_SENTINEL.len()..];
        }
        if !rest.is_empty() {
            parts.push(ArgPart::Literal(rest.to_string()));
        }
        if parts.is_empty() {
            parts.push(ArgPart::Literal(String::new()));
        }
        Self { parts }
    }

    fn render(&self, prompt: Option<&str>) -> String {
        let mut output = String::new();
        for part in &self.parts {
            match part {
                ArgPart::Literal(text) => output.push_str(text),
                ArgPart::Prompt => output.push_str(prompt.unwrap_or(PROMPT_PLACEHOLDER)),
            }
        }
        output
    }
}

/// 一条解析完成的 AI 命令。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiCommand {
    program: Program,
    args: Vec<ArgTemplate>,
    append_prompt: bool,
}

impl AiCommand {
    /// 解析命令行模板；含 `{prompt}` 时按该位置插入提示词，否则追加为最后一个参数。
    pub fn parse(spec: &str, lang: Language) -> Result<Self> {
        let spec = spec.trim();
        if spec.is_empty() {
            bail!("{}", lang.ai_command_empty());
        }
        let has_placeholder = spec.contains(PROMPT_PLACEHOLDER);
        let replaced = spec.replace(PROMPT_PLACEHOLDER, PROMPT_SENTINEL);
        if has_placeholder
            && let Ok(tokens) = split_command_line(&replaced, lang)
            && tokens
                .first()
                .is_some_and(|token| token.contains(PROMPT_SENTINEL))
        {
            bail!("{}", lang.ai_command_prompt_as_program());
        }
        let mut program = resolve_program(&replaced, lang)?;
        if program.bin.to_string_lossy().contains(PROMPT_SENTINEL) {
            bail!("{}", lang.ai_command_prompt_as_program());
        }
        let raw_args = std::mem::take(&mut program.args);
        let args = raw_args.iter().map(|arg| ArgTemplate::parse(arg)).collect();
        Ok(Self {
            program,
            args,
            append_prompt: !has_placeholder,
        })
    }

    pub fn command_for(&self, prompt: &str) -> Command {
        let prompt = prompt_for_command(prompt, self.program.uses_batch_forwarding());
        let mut command = self.program.command();
        isolate_process_group(&mut command);
        for arg in &self.args {
            command.arg(arg.render(Some(prompt.as_ref())));
        }
        if self.append_prompt {
            command.arg(prompt.as_ref());
        }
        command
    }

    pub fn describe(&self) -> String {
        let mut parts = vec![self.program.describe()];
        parts.extend(self.args.iter().map(|arg| arg.render(None)));
        if self.append_prompt {
            parts.push(PROMPT_PLACEHOLDER.to_string());
        }
        parts.join(" ")
    }
}

fn spawn_reader<R: Read + Send + 'static>(
    mut source: R,
) -> mpsc::Receiver<std::io::Result<Vec<u8>>> {
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let mut buffer = Vec::new();
        let result = source
            .by_ref()
            .take(MAX_AI_OUTPUT_BYTES + 1)
            .read_to_end(&mut buffer)
            .map(|_| buffer);
        let _ = sender.send(result);
    });
    receiver
}

fn receive_reader(
    receiver: mpsc::Receiver<std::io::Result<Vec<u8>>>,
    timeout: Option<Duration>,
    started: Instant,
    lang: Language,
) -> Result<Vec<u8>> {
    let result = match timeout {
        Some(timeout) => {
            let remaining = timeout
                .saturating_sub(started.elapsed())
                .max(Duration::from_millis(100));
            receiver.recv_timeout(remaining).map_err(|err| match err {
                mpsc::RecvTimeoutError::Timeout => {
                    anyhow!("{}", lang.ai_timeout(timeout.as_secs()))
                }
                mpsc::RecvTimeoutError::Disconnected => {
                    anyhow!("{}", lang.ai_reader_thread_failed())
                }
            })?
        }
        None => receiver
            .recv()
            .map_err(|_| anyhow!("{}", lang.ai_reader_thread_failed()))?,
    };
    result.context(lang.ai_output_read_failed())
}

fn truncate_stderr(text: &str) -> String {
    if text.chars().count() <= MAX_STDERR_CHARS {
        return text.to_string();
    }
    let mut truncated: String = text.chars().take(MAX_STDERR_CHARS).collect();
    truncated.push('…');
    truncated
}

/// 准备传给命令行的提示词。
///
/// Windows 批处理命令行以换行分隔命令，标准库也会拒绝含 `\r` / `\n` 的
/// `.cmd` / `.bat` 参数；而提示词模板通常是多行文本。对批处理目标把换行
/// 折叠成空格，避免参数被截断或启动失败；其它目标（含普通 `.exe`）保持原样。
fn prompt_for_command(prompt: &str, batch_forwarded: bool) -> Cow<'_, str> {
    if !batch_forwarded || !(prompt.contains('\r') || prompt.contains('\n')) {
        return Cow::Borrowed(prompt);
    }
    let mut flattened = String::with_capacity(prompt.len());
    let mut chars = prompt.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                flattened.push(' ');
            }
            '\n' => flattened.push(' '),
            other => flattened.push(other),
        }
    }
    Cow::Owned(flattened)
}

/// 去掉模型习惯性加上的标题，并清理行尾空格与多余空行。
pub fn sanitize_generated_note(markdown: &str) -> String {
    let markdown = markdown.strip_prefix('\u{feff}').unwrap_or(markdown);
    let lines: Vec<&str> = markdown.lines().map(str::trim_end).collect();
    let mut start = 0;
    if let Some(index) = lines.iter().position(|line| !line.trim().is_empty()) {
        start = if lines[index].trim_start().starts_with("# ") {
            index + 1
        } else {
            index
        };
    }
    let mut output = String::new();
    for line in &lines[start..] {
        if line.trim().is_empty() && (output.is_empty() || output.ends_with("\n\n")) {
            continue;
        }
        output.push_str(line);
        output.push('\n');
    }
    while output.ends_with("\n\n") {
        output.pop();
    }
    output
}

/// 把命令与输出语言填进提示词模板；`{{command}}` 最后替换，避免二次展开。
fn build_prompt(command: &str, language: &str, template: &str) -> String {
    template
        .replace("{{language}}", language)
        .replace("{{command}}", command)
}

/// 读取用户自定义提示词模板；不存在或只有空白时回落内置默认。
fn load_prompt_template(path: &Path, lang: Language) -> Result<String> {
    match fs::read_to_string(path) {
        Ok(raw) if !raw.trim().is_empty() => Ok(raw),
        Ok(_) => {
            debug_log!(
                "ai::load_prompt_template: {} 为空，改用内置提示词",
                path.display()
            );
            Ok(DEFAULT_PROMPT.to_string())
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(DEFAULT_PROMPT.to_string()),
        Err(err) => Err(err).with_context(|| lang.prompt_read_failed(&path.display().to_string())),
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_template_and_placeholder_order() {
        assert!(DEFAULT_PROMPT.contains("{{command}}") && DEFAULT_PROMPT.contains("{{language}}"));
        assert_eq!(
            build_prompt("{{language}}", "en", "命令={{command}} 语言={{language}}"),
            "命令={{language}} 语言=en"
        );
        assert!(build_prompt("grep", "zh-CN", DEFAULT_PROMPT).contains("10~25 行"));
        let temp = tempfile::tempdir().expect("tempdir");
        let path = temp.path().join("AGENTS.md");
        assert_eq!(
            load_prompt_template(&path, Language::Zh).expect("缺失"),
            DEFAULT_PROMPT
        );
        fs::write(&path, "   \n").expect("写空");
        assert_eq!(
            load_prompt_template(&path, Language::Zh).expect("空白"),
            DEFAULT_PROMPT
        );
        fs::write(&path, "自定义 {{command}}\n").expect("写");
        assert_eq!(
            load_prompt_template(&path, Language::Zh).expect("读取"),
            "自定义 {{command}}\n"
        );
    }

    #[test]
    fn sanitize_and_parse_ai_command() {
        let raw = "# grep 命令速查\n\n`grep`：搜索文本。  \n\n\n\n```bash\ngrep x f\n```\n\n";
        assert_eq!(
            sanitize_generated_note(raw),
            "`grep`：搜索文本。\n\n```bash\ngrep x f\n```\n"
        );
        assert_eq!(
            sanitize_generated_note("`pwd`：显示当前工作目录。\n\n## 输出格式\n"),
            "`pwd`：显示当前工作目录。\n\n## 输出格式\n"
        );
        assert_eq!(sanitize_generated_note("# 只有标题\n"), "");
        assert_eq!(
            sanitize_generated_note("\u{feff}# 标题\n\n正文\n"),
            "正文\n"
        );
        let exe = std::env::current_exe().expect("current_exe");
        let command_args = |command: &AiCommand, prompt: &str| -> Vec<String> {
            command
                .command_for(prompt)
                .get_args()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect()
        };
        let appended = AiCommand::parse(&format!("\"{}\" -c echo", exe.display()), Language::Zh)
            .expect("解析");
        assert!(appended.program.args.is_empty());
        assert_eq!(command_args(&appended, "PROMPT"), ["-c", "echo", "PROMPT"]);
        let placed = AiCommand::parse(
            &format!("\"{}\" -c {{prompt}} --flag", exe.display()),
            Language::Zh,
        )
        .expect("解析");
        assert_eq!(command_args(&placed, "PROMPT"), ["-c", "PROMPT", "--flag"]);
        assert!(placed.describe().contains("-c {prompt} --flag"));
        let embedded = AiCommand::parse(
            &format!("\"{}\" --prompt={{prompt}} -x {{prompt}}", exe.display()),
            Language::Zh,
        )
        .expect("解析");
        assert_eq!(command_args(&embedded, "P"), ["--prompt=P", "-x", "P"]);
        let err = AiCommand::parse("{prompt} --flag", Language::Zh).expect_err("占位符不能当程序");
        assert!(format!("{err:#}").contains("可执行文件名"));
        assert!(AiCommand::parse("{prompt}", Language::Zh).is_err());
        assert!(AiCommand::parse("   ", Language::Zh).is_err());
        assert!(
            format!(
                "{:#}",
                AiCommand::parse("__gg_no_such_ai__", Language::Zh).unwrap_err()
            )
            .contains("__gg_no_such_ai__")
        );
    }

    #[test]
    fn batch_prompt_flattens_newlines_and_keeps_cmd_metacharacters() {
        let prompt = "第一行 %s \"引号\" %PATH% & | ^ ! ( ) \\\r\n第二行\n第三行";
        assert_eq!(prompt_for_command(prompt, false).as_ref(), prompt);
        assert_eq!(
            prompt_for_command(prompt, true).as_ref(),
            "第一行 %s \"引号\" %PATH% & | ^ ! ( ) \\ 第二行 第三行"
        );
        assert_eq!(prompt_for_command("单行", true).as_ref(), "单行");
        assert_eq!(
            prompt_for_command("甲\r乙\r\n丙", true).as_ref(),
            "甲 乙 丙"
        );
    }

    #[test]
    fn reader_times_out_without_blocking_forever() {
        let (sender, receiver) = mpsc::channel();
        let started = Instant::now();
        let err = receive_reader(
            receiver,
            Some(Duration::from_millis(50)),
            started,
            Language::Zh,
        )
        .expect_err("应超时");
        assert!(format!("{err:#}").contains("未返回"), "{err:#}");
        assert!(started.elapsed() < Duration::from_secs(2));
        drop(sender);
    }
}
