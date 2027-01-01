//! 可执行命令字符串解析：支持带参数的路径、引号与 Windows 反斜杠。

use crate::i18n::Language;
use anyhow::{Context, Result, anyhow, bail};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus};
use std::time::{Duration, Instant};

const POLL_INTERVAL: Duration = Duration::from_millis(20);

/// 等待子进程退出，超时则杀死并回收；`Ok(None)` 表示已超时。
pub fn wait_with_timeout(child: &mut Child, timeout: Duration) -> io::Result<Option<ExitStatus>> {
    let Some(deadline) = Instant::now().checked_add(timeout) else {
        return child.wait().map(Some);
    };
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(Some(status)),
            Ok(None) => {}
            Err(err) => {
                terminate(child);
                return Err(err);
            }
        }
        if Instant::now() >= deadline {
            terminate(child);
            return Ok(None);
        }
        std::thread::sleep(POLL_INTERVAL);
    }
}

/// 终止子进程及后代：Windows 批处理会留下仍持有管道的孙进程。
///
/// Unix 上依赖子进程以独立进程组启动（见 [`isolate_process_group`]）；
/// 若未隔离，只能杀掉直接子进程，孙进程仍会残留。
pub fn terminate(child: &mut Child) {
    #[cfg(target_os = "windows")]
    {
        let pid = child.id().to_string();
        let _ = Command::new("taskkill")
            .args(["/F", "/T", "/PID", &pid])
            .output();
    }
    #[cfg(unix)]
    if let Ok(raw) = i32::try_from(child.id())
        && let Some(pgid) = rustix::process::Pid::from_raw(raw)
    {
        // 在回收子进程前杀进程组，避免 pid 被复用后误伤无关进程。
        let _ = rustix::process::kill_process_group(pgid, rustix::process::Signal::KILL);
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// 让命令在独立进程组中启动，使超时终止能清理包装脚本留下的孙进程（Unix）。
///
/// 仅适用于不直接占用终端的子进程（如 AI 命令）；交互式编辑器若脱离前台
/// 进程组，会因终端的作业控制而收不到中断、甚至被挂起。
pub fn isolate_process_group(command: &mut Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    #[cfg(not(unix))]
    let _ = command;
}

/// 解析后的可执行程序：真实路径 + 独立参数。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    pub bin: PathBuf,
    pub args: Vec<String>,
}

impl Program {
    /// 构造用于启动的 [`Command`]。
    ///
    /// Windows 上 `.cmd` / `.bat` 无法被 `CreateProcess` 直接执行，标准库会
    /// 识别这类脚本并改经 `cmd.exe` 执行，同时按 cmd 的规则转义参数。不要再
    /// 手动拼 `cmd /C`：普通参数的引号规则不适用于 cmd，提示词中的 `%` 等
    /// 会被 cmd 再次展开或截断。
    pub fn command(&self) -> Command {
        let mut command = Command::new(&self.bin);
        command.args(&self.args);
        command
    }

    /// 是否由 `cmd.exe` 按批处理方式转发执行（Windows 的 `.cmd` / `.bat`）。
    ///
    /// 批处理命令行受 cmd 语法限制，调用方需要据此调整参数内容（如折叠换行）。
    pub fn uses_batch_forwarding(&self) -> bool {
        cfg!(windows) && is_batch_script(&self.bin)
    }

    /// 把参数拼成命令行字符串，仅用于错误提示。
    pub fn describe(&self) -> String {
        let mut parts = vec![self.bin.display().to_string()];
        parts.extend(self.args.iter().cloned());
        parts.join(" ")
    }
}

/// 按扩展名判断是否为 Windows 批处理脚本（不区分大小写）。
fn is_batch_script(bin: &Path) -> bool {
    bin.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("cmd") || ext.eq_ignore_ascii_case("bat"))
}

/// 解析可执行命令字符串；可执行文件必须真实存在。
pub fn resolve_program(spec: &str, lang: Language) -> Result<Program> {
    let spec = spec.trim();
    if spec.is_empty() {
        bail!("{}", lang.program_empty());
    }

    let expanded = expand_tilde(spec);
    if let Ok(bin) = which::which(&expanded) {
        return Ok(Program {
            bin,
            args: Vec::new(),
        });
    }

    let tokens = split_command_line(spec, lang)?;
    if let Some(program) = resolve_by_longest_prefix(&tokens) {
        return Ok(program);
    }

    let (program, args) = tokens
        .split_first()
        .ok_or_else(|| anyhow!("{}", lang.program_empty()))?;
    let bin =
        which::which(expand_tilde(program)).with_context(|| lang.program_not_found(program))?;
    Ok(Program {
        bin,
        args: args.to_vec(),
    })
}

/// 按 shell 词法切词，支持引号分组；刻意不把反斜杠当转义（保护 Windows 路径）。
pub fn split_command_line(spec: &str, lang: Language) -> Result<Vec<String>> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_token = false;
    let mut quote: Option<char> = None;

    for ch in spec.chars() {
        if let Some(open) = quote {
            if ch == open {
                quote = None;
            } else {
                current.push(ch);
            }
            continue;
        }
        match ch {
            '\'' | '"' => {
                quote = Some(ch);
                in_token = true;
            }
            c if c.is_whitespace() => {
                if in_token {
                    tokens.push(std::mem::take(&mut current));
                    in_token = false;
                }
            }
            c => {
                current.push(c);
                in_token = true;
            }
        }
    }
    if quote.is_some() {
        bail!("{}", lang.command_line_split_failed(spec));
    }
    if in_token {
        tokens.push(current);
    }
    Ok(tokens)
}

/// 路径含空格又未加引号时，按最长前缀逐段合并重试。
fn resolve_by_longest_prefix(tokens: &[String]) -> Option<Program> {
    if tokens.len() < 2 {
        return None;
    }
    for split_at in (1..tokens.len()).rev() {
        let candidate = tokens[..split_at].join(" ");
        if let Ok(bin) = which::which(expand_tilde(&candidate)) {
            return Some(Program {
                bin,
                args: tokens[split_at..].to_vec(),
            });
        }
    }
    None
}

fn expand_tilde(spec: &str) -> PathBuf {
    if let Some(home) = dirs::home_dir() {
        if spec == "~" {
            return home;
        }
        if let Some(rest) = spec.strip_prefix("~/").or_else(|| spec.strip_prefix("~\\")) {
            return home.join(rest);
        }
    }
    PathBuf::from(spec)
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_and_splits_command_lines() {
        assert_eq!(
            resolve_program("  ", Language::En).unwrap_err().to_string(),
            "Executable command cannot be empty"
        );
        let err = resolve_program("__gg_missing_binary__", Language::Zh).expect_err("必须失败");
        assert!(format!("{err:#}").contains("__gg_missing_binary__"));
        assert!(
            format!(
                "{:#}",
                resolve_program("__gg_missing_binary__", Language::En).unwrap_err()
            )
            .contains("not found")
        );
        let split = |spec: &str| split_command_line(spec, Language::Zh).expect("切分");
        assert_eq!(
            split(r"C:\Tools\tool.exe --flag value"),
            ["C:\\Tools\\tool.exe", "--flag", "value"]
                .map(str::to_string)
                .to_vec()
        );
        assert_eq!(
            split("  \"a b\"  'c d'  e  "),
            ["a b", "c d", "e"].map(str::to_string).to_vec()
        );
        assert_eq!(split("cmd \"\""), vec!["cmd".to_string(), String::new()]);
        assert!(
            format!(
                "{:#}",
                resolve_program("\"unterminated", Language::Zh).unwrap_err()
            )
            .contains("引号")
        );
        #[cfg(unix)]
        {
            let sh = resolve_program("sh", Language::Zh).expect("解析 sh");
            assert!(sh.bin.is_absolute() && sh.args.is_empty());
        }
        if let Some(home) = dirs::home_dir() {
            assert_eq!(expand_tilde("~"), home);
            assert_eq!(expand_tilde("~/x"), home.join("x"));
            assert_eq!(expand_tilde("~\\x"), home.join("x"));
        }
    }

    #[test]
    fn detects_batch_scripts_only_on_windows() {
        assert!(is_batch_script(Path::new(r"C:\Tools\claude.CMD")));
        assert!(is_batch_script(Path::new(r"C:\Tools\tool.bat")));
        assert!(!is_batch_script(Path::new(r"C:\Tools\claude.exe")));
        assert!(!is_batch_script(Path::new(r"C:\Tools\claude.ps1")));
        assert!(!is_batch_script(Path::new(r"C:\Tools\cmd")));

        let program = |bin: &str| Program {
            bin: PathBuf::from(bin),
            args: Vec::new(),
        };
        assert_eq!(program("claude.cmd").uses_batch_forwarding(), cfg!(windows));
        assert!(!program("claude.exe").uses_batch_forwarding());
    }

    #[cfg(unix)]
    #[test]
    fn wait_with_timeout_accepts_huge_timeout() {
        let mut child = std::process::Command::new("sh")
            .arg("-c")
            .arg("exit 0")
            .spawn()
            .expect("启动 sh");
        let status = wait_with_timeout(&mut child, Duration::MAX).expect("等待");
        assert!(status.is_some_and(|status| status.success()));
    }

    #[cfg(unix)]
    #[test]
    fn wait_with_timeout_kills_hung_process() {
        let mut command = std::process::Command::new("sh");
        command.arg("-c").arg("sleep 60");
        isolate_process_group(&mut command);
        let mut child = command.spawn().expect("启动 sh");
        let started = Instant::now();
        assert!(
            wait_with_timeout(&mut child, Duration::from_millis(150))
                .expect("等待")
                .is_none()
        );
        assert!(started.elapsed() < Duration::from_secs(5));
        assert!(child.try_wait().expect("try_wait").is_some());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn wait_with_timeout_kills_grandchildren_in_process_group() {
        use std::io::{BufRead, BufReader};
        use std::process::Stdio;

        let mut command = std::process::Command::new("sh");
        command
            .args(["-c", "sleep 60 & echo $!; wait"])
            .stdout(Stdio::piped());
        isolate_process_group(&mut command);
        let mut child = command.spawn().expect("启动 sh");
        let stdout = child.stdout.take().expect("stdout 管道");
        let mut line = String::new();
        BufReader::new(stdout)
            .read_line(&mut line)
            .expect("读取孙进程 pid");
        let grandchild = line.trim().parse::<u32>().expect("解析孙进程 pid");

        assert!(
            wait_with_timeout(&mut child, Duration::from_millis(150))
                .expect("等待")
                .is_none()
        );

        let deadline = Instant::now() + Duration::from_secs(2);
        while process_is_alive(grandchild) {
            assert!(Instant::now() < deadline, "孙进程 {grandchild} 仍在运行");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// 僵尸进程已不再运行；容器里的 PID 1 可能不会立刻回收孤儿进程。
    #[cfg(target_os = "linux")]
    fn process_is_alive(pid: u32) -> bool {
        match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
            Ok(stat) => {
                let state = stat
                    .rsplit_once(')')
                    .and_then(|(_, rest)| rest.split_whitespace().next());
                !matches!(state, Some("Z") | Some("X"))
            }
            Err(_) => false,
        }
    }
}
