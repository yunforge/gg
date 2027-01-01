//! Markdown 渲染：终端（优先 glow）与浏览器两条路径。

use crate::i18n::Language;
use crate::utils::debug_log;
use crate::utils::eprintln_safe;
use crate::utils::platform::{self, OpenTarget};
use crate::utils::process::{Program, resolve_program};
use crate::utils::syntax;
use anyhow::{Context, Result, bail};
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd, html};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, SystemTime};

/// 浏览器渲染临时文件的最长保留时长。
const STALE_RENDER_MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputTarget {
    Terminal,
    Browser,
}

pub struct MarkdownRenderer {
    lang: Language,
}

impl MarkdownRenderer {
    pub fn new(lang: Language) -> Self {
        Self { lang }
    }

    /// `command` 是笔记对应的命令名，浏览器模式下用于页面标题与书脊栏。
    pub fn render(&self, markdown: &str, target: OutputTarget, command: &str) -> Result<()> {
        match target {
            OutputTarget::Terminal => self.render_to_terminal(markdown),
            OutputTarget::Browser => self.render_to_browser(markdown, command),
        }
    }

    /// 终端渲染失败时降级为原始 Markdown；标准输出写失败时返回错误。
    fn render_to_terminal(&self, markdown: &str) -> Result<()> {
        if let Err(err) = self.render_with_glow(markdown) {
            eprintln_safe!("{}", self.lang.glow_failed(&err.to_string()));
            let text = if markdown.ends_with('\n') {
                markdown.to_string()
            } else {
                format!("{markdown}\n")
            };
            crate::utils::output::write_text(io::stdout().lock(), &text, self.lang)?;
        }
        Ok(())
    }

    fn render_to_browser(&self, markdown: &str, command: &str) -> Result<()> {
        let html = convert_md_to_html(markdown, self.lang, command);
        let dir = browser_cache_dir(self.lang)?;
        prune_stale_render_files(&dir, STALE_RENDER_MAX_AGE);

        let mut file = tempfile::Builder::new()
            .prefix("gg-render-")
            .suffix(".html")
            .tempfile_in(&dir)
            .with_context(|| self.lang.temp_file_create_failed())?;
        let shown = file.path().display().to_string();
        file.write_all(html.as_bytes())
            .with_context(|| self.lang.temp_file_write_failed(&shown))?;
        file.flush()
            .with_context(|| self.lang.temp_file_flush_failed(&shown))?;

        // 浏览器异步读取，临时文件不能在这里删除，交给后续的定期清理回收。
        let (_file, path) = file.keep().context(self.lang.temp_file_keep_failed())?;
        debug_log!(
            "render::render_to_browser: markdown {} 字节 -> {}",
            markdown.len(),
            path.display()
        );
        if let Err(err) = platform::open_path(&path, OpenTarget::Browser, self.lang) {
            let _ = fs::remove_file(&path);
            return Err(anyhow::anyhow!(
                "{}",
                self.lang
                    .browser_open_failed(&path.display().to_string(), &format!("{err:#}"))
            ));
        }
        Ok(())
    }

    fn render_with_glow(&self, markdown: &str) -> Result<()> {
        let spec = glow_bin();
        let program =
            resolve_program(&spec, self.lang).with_context(|| self.lang.glow_not_found(&spec))?;
        match run_glow_via_stdin(&program, markdown, self.lang) {
            Ok(()) => Ok(()),
            Err(stdin_err) => {
                debug_log!("render::render_with_glow: stdin 模式失败: {stdin_err}, 回退文件模式");
                run_glow_via_file(&program, markdown, self.lang).map_err(|file_err| {
                    anyhow::anyhow!(
                        "{}",
                        self.lang
                            .glow_modes_failed(&stdin_err.to_string(), &file_err.to_string())
                    )
                })
            }
        }
    }
}

fn run_glow_via_stdin(program: &Program, markdown: &str, lang: Language) -> Result<()> {
    let mut child = program
        .command()
        .arg("-")
        .stdin(Stdio::piped())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .spawn()
        .with_context(|| lang.program_spawn_failed(&program.describe()))?;

    // glow 可能提前退出导致 EPIPE；无论如何都要等待并回收，避免僵尸进程。
    let write_result = match child.stdin.take() {
        Some(mut stdin) => stdin.write_all(markdown.as_bytes()),
        None => Ok(()),
    };
    let status = child.wait().context(lang.glow_wait_failed())?;
    if let Err(err) = &write_result {
        debug_log!("render::run_glow_via_stdin: 写入 stdin 失败: {err}");
    }
    if status.success() || exited_by_broken_pipe(&status) {
        return Ok(());
    }
    let detail = match write_result {
        Ok(()) => String::new(),
        Err(err) => format!("（{}）", lang.glow_stdin_write_failed(&err.to_string())),
    };
    bail!("{}", lang.glow_exit_code(&status.to_string(), &detail))
}

fn run_glow_via_file(program: &Program, markdown: &str, lang: Language) -> Result<()> {
    let mut file = tempfile::Builder::new()
        .prefix("gg-render-")
        .suffix(".md")
        .tempfile()
        .context(lang.temp_file_create_failed())?;
    let shown = file.path().display().to_string();
    file.write_all(markdown.as_bytes())
        .with_context(|| lang.temp_file_write_failed(&shown))?;
    file.flush()
        .with_context(|| lang.temp_file_flush_failed(&shown))?;

    let status = program
        .command()
        .arg(file.path())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
        .with_context(|| lang.program_spawn_failed(&program.describe()))?;
    if status.success() || exited_by_broken_pipe(&status) {
        return Ok(());
    }
    bail!("{}", lang.glow_file_exit_code(&status.to_string(), &shown));
}

/// 下游管道提前关闭时 glow 会以 SIGPIPE / 141 退出，这属于正常结束。
fn exited_by_broken_pipe(status: &std::process::ExitStatus) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if status.signal() == Some(13) {
            return true;
        }
    }
    status.code() == Some(141)
}

fn glow_bin() -> String {
    std::env::var("GG_GLOW_BIN")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "glow".to_string())
}

/// 浏览器渲染产物集中目录（平台缓存目录，拿不到时退回系统临时目录）。
fn browser_cache_dir(lang: Language) -> Result<PathBuf> {
    let dir = dirs::cache_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("gg");
    fs::create_dir_all(&dir)
        .with_context(|| lang.temp_dir_create_failed(&dir.display().to_string()))?;
    Ok(dir)
}

/// 浏览器异步读取文件，渲染产物只能事后回收。
fn prune_stale_render_files(dir: &Path, max_age: Duration) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let is_render_artifact = path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("gg-render-") && name.ends_with(".html"));
        if !is_render_artifact {
            continue;
        }
        let age = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|modified| SystemTime::now().duration_since(modified).ok());
        if age.is_some_and(|age| age > max_age) {
            debug_log!("render::prune_stale_render_files: 回收 {}", path.display());
            let _ = fs::remove_file(&path);
        }
    }
}

const TEMPLATE: &str = include_str!("assets/note_template.html");

/// 把 Markdown 与元信息填进模板。单趟替换，替换结果不会被再次当作占位符展开。
fn convert_md_to_html(markdown: &str, lang: Language, command: &str) -> String {
    let command_html = syntax::escape_html(command);
    let body = markdown_to_html_body(markdown);
    fill_template(
        TEMPLATE,
        &[
            ("{{lang}}", lang.code()),
            ("{{command}}", command_html.as_str()),
            ("{{body}}", body.as_str()),
        ],
    )
}

fn fill_template(template: &str, replacements: &[(&str, &str)]) -> String {
    let mut output = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(index) = rest.find("{{") {
        output.push_str(&rest[..index]);
        let after = &rest[index..];
        if let Some((key, value)) = replacements.iter().find(|(key, _)| after.starts_with(key)) {
            output.push_str(value);
            rest = &after[key.len()..];
        } else {
            output.push_str("{{");
            rest = &after[2..];
        }
    }
    output.push_str(rest);
    output
}

fn markdown_to_html_body(markdown: &str) -> String {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_HEADING_ATTRIBUTES
        | Options::ENABLE_SMART_PUNCTUATION;
    // 原始 HTML 必须在代码块高亮之前降级为纯文本，否则会把可信的 `Event::Html` 也转义。
    let events: Vec<Event> = Parser::new_ext(markdown, options)
        .map(sanitize_event)
        .map(escape_raw_html)
        .collect();
    let mut html_output = String::new();
    html::push_html(&mut html_output, highlight_code_blocks(events).into_iter());
    html_output
}

/// 过滤危险链接协议与标题自定义属性（AI 笔记属于不可信输入）。
fn sanitize_event(event: Event<'_>) -> Event<'_> {
    match event {
        Event::Start(Tag::Link {
            link_type,
            dest_url,
            title,
            id,
        }) => Event::Start(Tag::Link {
            link_type,
            dest_url: sanitize_url(&dest_url).into(),
            title,
            id,
        }),
        Event::Start(Tag::Image {
            link_type,
            dest_url,
            title,
            id,
        }) => {
            let safe = sanitize_url(&dest_url);
            Event::Start(Tag::Image {
                link_type,
                dest_url: if safe.is_empty() {
                    "#".to_string()
                } else {
                    safe
                }
                .into(),
                title,
                id,
            })
        }
        Event::Start(Tag::Heading {
            level,
            id,
            classes,
            attrs: _,
        }) => Event::Start(Tag::Heading {
            level,
            id,
            classes,
            attrs: Vec::new(),
        }),
        other => other,
    }
}

fn sanitize_url(url: &str) -> String {
    let probe: String = url
        .chars()
        .filter(|ch| !ch.is_ascii_control() && !ch.is_ascii_whitespace())
        .collect();
    if let Some(colon) = probe.find(':') {
        let scheme = &probe[..colon];
        let is_scheme = scheme
            .chars()
            .next()
            .is_some_and(|ch| ch.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '+' | '-' | '.'));
        if is_scheme {
            let scheme = scheme.to_ascii_lowercase();
            let allowed = matches!(
                scheme.as_str(),
                "http" | "https" | "mailto" | "tel" | "ftp" | "ftps"
            );
            if !allowed {
                return String::new();
            }
        }
    }
    url.to_string()
}

/// 把笔记里的原始 HTML 降级为纯文本（AI 笔记属于不可信输入）。
fn escape_raw_html(event: Event<'_>) -> Event<'_> {
    match event {
        Event::Html(raw) | Event::InlineHtml(raw) => Event::Text(raw),
        other => other,
    }
}

/// 在事件流上把整个代码块替换成带高亮 span 的 HTML。
fn highlight_code_blocks(events: Vec<Event<'_>>) -> Vec<Event<'_>> {
    let mut out: Vec<Event> = Vec::with_capacity(events.len());
    let mut index = 0usize;
    while index < events.len() {
        let Event::Start(Tag::CodeBlock(kind)) = &events[index] else {
            out.push(events[index].clone());
            index += 1;
            continue;
        };
        let lang = match kind {
            CodeBlockKind::Fenced(info) => info.split_whitespace().next().unwrap_or("").to_string(),
            CodeBlockKind::Indented => String::new(),
        };
        let mut code = String::new();
        let mut cursor = index + 1;
        while let Some(Event::Text(text)) = events.get(cursor) {
            code.push_str(text);
            cursor += 1;
        }
        if !matches!(events.get(cursor), Some(Event::End(TagEnd::CodeBlock))) {
            out.extend(events[index..cursor].iter().cloned());
            index = cursor;
            continue;
        }
        let code = code.strip_suffix('\n').unwrap_or(&code);
        out.push(Event::Html(render_code_block(code, &lang).into()));
        index = cursor + 1;
    }
    out
}

fn render_code_block(code: &str, lang: &str) -> String {
    let class: String = lang
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '+'))
        .take(24)
        .collect();
    let class_attr = if class.is_empty() {
        String::new()
    } else {
        format!(" class=\"language-{class}\"")
    };
    format!(
        "<pre><code{class_attr}>{}</code></pre>\n",
        syntax::highlight(code, lang)
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn render(markdown: &str) -> String {
        convert_md_to_html(markdown, Language::Zh, "demo")
    }

    #[test]
    fn raw_html_and_command_names_are_escaped() {
        let html = render(
            "# hi\n\n<script>x</script>\n\n<img src=x onerror=\"alert(1)\">\n\n行内 <b>粗体</b> 与 <a href=\"javascript:alert(1)\">链接</a>\n\n`<b>`\n",
        );
        for raw in ["<script", "<img", "<b>", "<a href"] {
            assert!(!html.contains(raw), "{raw} 被透传:\n{html}");
        }
        assert!(
            html.contains("<h1>hi</h1>")
                && html.contains("&lt;b&gt;粗体&lt;/b&gt;")
                && html.contains("&lt;b&gt;")
        );
        assert!(!html.contains("{{") && html.contains("lang=\"zh\""));
        let escaped = convert_md_to_html("正文", Language::Zh, "<b>&\"'");
        assert!(!escaped.contains("<b>&") && escaped.contains("&lt;b&gt;&amp;&quot;&#39;"));
        let normal = convert_md_to_html("正文", Language::Zh, "systemctl");
        assert!(normal.contains("<title>systemctl · gg</title>"));
        assert!(normal.contains(r#"<div class="rail__cmd">systemctl</div>"#));
    }

    #[test]
    fn dangerous_links_and_heading_attributes_are_sanitized() {
        let html = render(
            "# 标题 {#keep .cls onclick=\"alert(1)\"}\n\n\
             [js](javascript:alert(1)) [ent](javascript&colon;alert(1)) [data](data:text/html,x) [ok](https://example.com) [rel](./x)\n\n\
             ![img](javascript:alert(1))\n",
        );
        for bad in [
            r#"href="javascript"#,
            r#"href="data"#,
            r#"src="javascript"#,
            "onclick",
        ] {
            assert!(!html.contains(bad), "{bad} 未过滤:\n{html}");
        }
        assert!(html.contains(r#"href="https://example.com""#));
        assert!(html.contains(r#"href="./x""#));
        assert!(html.contains(r#"id="keep""#));
    }

    #[test]
    fn template_placeholders_are_not_expanded_twice() {
        let html = convert_md_to_html("正文", Language::Zh, "{{body}}");
        assert!(html.contains("<title>{{body}} · gg</title>"));
        assert!(html.contains(r#"<div class="rail__cmd">{{body}}</div>"#));
        assert_eq!(html.matches("<p>正文</p>").count(), 1, "{html}");
        let html = convert_md_to_html("正文", Language::Zh, "{{lang}}");
        assert!(html.contains("<title>{{lang}} · gg</title>"));
    }

    #[cfg(unix)]
    #[test]
    fn broken_pipe_glow_exit_is_treated_as_success() {
        let program = Program {
            bin: which::which("sh").expect("sh"),
            args: Vec::new(),
        };
        run_glow_via_stdin(&program, "exit 141\n", Language::Zh).expect("141 应视为正常结束");
        assert!(run_glow_via_stdin(&program, "exit 1\n", Language::Zh).is_err());
    }

    #[test]
    fn markdown_options_and_task_list_markup_work() {
        let markdown = "# 标题 {#custom-id}\n\n~~删除~~\n\n- [ ] 待办\n- [x] 完成\n\n引号 \"测试\" 与 -- 破折号\n\n脚注[^1]\n\n[^1]: 脚注内容\n\n| a | b |\n|---|---|\n| 1 | 2 |\n";
        let html = render(markdown);
        for needle in [
            r#"<h1 id="custom-id">"#,
            "<del>删除</del>",
            r#"type="checkbox""#,
            "checked",
            "“",
            "”",
            r#"class="footnote-reference""#,
            r#"class="footnote-definition""#,
            "<table>",
        ] {
            assert!(html.contains(needle), "缺少 `{needle}`:\n{html}");
        }
        assert!(html.contains('–') || html.contains('—'));
        assert!(html.contains("<li><input") && !html.contains("task-list-item"));
        assert!(!TEMPLATE.contains("task-list-item"));
        assert!(TEMPLATE.contains(r#"li:has(input[type="checkbox"])"#));
    }

    fn template_css() -> &'static str {
        TEMPLATE
            .split_once("<style>")
            .and_then(|(_, r)| r.split_once("</style>"))
            .map(|(c, _)| c)
            .expect("style")
    }

    fn strip_comments(css: &str) -> String {
        let mut out = String::new();
        let mut rest = css;
        while let Some(i) = rest.find("/*") {
            out.push_str(&rest[..i]);
            rest = rest[i + 2..]
                .find("*/")
                .map_or("", |j| &rest[i + 2 + j + 2..]);
        }
        out.push_str(rest);
        out
    }

    fn strip_roots(css: &str) -> String {
        let mut out = String::new();
        let mut rest = css;
        while let Some(i) = rest.find(":root") {
            out.push_str(&rest[..i]);
            let after = &rest[i + 5..];
            let Some(open) = after.find('{') else { break };
            let mut depth = 1usize;
            let mut end = after.len();
            for (j, ch) in after[open + 1..].char_indices() {
                match ch {
                    '{' => depth += 1,
                    '}' if depth == 1 => {
                        end = open + 1 + j + 1;
                        break;
                    }
                    '}' => depth -= 1,
                    _ => {}
                }
            }
            rest = &after[end..];
        }
        out.push_str(rest);
        out
    }

    #[test]
    fn template_css_has_no_dead_classes_or_unthemed_colors() {
        let css = strip_comments(template_css());
        let sample = "# 标题\n\n定义 `grep` 与 [链接](https://example.com)。\n\n- 无序项\n- [ ] 待办\n\n1. 有序项\n\n```bash\n# 注释\n$ grep -rn \"TODO\" ./src\n$ for f in *.md; do echo \"$f\"; done\n$ test -f /tmp/x && echo $HOME || exit 1\n```\n\n| 参数 | 说明 |\n|---|---|\n| `-i` | 忽略大小写 |\n\n> 旁注\n\n---\n\n脚注[^1]\n\n[^1]: 脚注内容\n";
        let html = render(sample);
        let emitted: BTreeSet<String> = html
            .split("class=\"")
            .skip(1)
            .filter_map(|r| r.split('"').next())
            .flat_map(|v| v.split_whitespace().map(str::to_string))
            .collect();
        let classes: BTreeSet<String> = css
            .char_indices()
            .filter(|(_, c)| *c == '.')
            .filter_map(|(i, _)| {
                let name: String = css[i + 1..]
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
                    .collect();
                name.chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphabetic())
                    .then_some(name)
            })
            .collect();
        let dead: Vec<_> = classes.difference(&emitted).collect();
        assert!(dead.is_empty(), "CSS 死选择器: {dead:?}");
        let content = strip_roots(&css);
        let mut offenders = Vec::new();
        for (i, ch) in content.char_indices() {
            if ch == '#' {
                let hex: String = content[i + 1..]
                    .chars()
                    .take_while(|c| c.is_ascii_hexdigit())
                    .collect();
                if matches!(hex.len(), 3 | 6) {
                    offenders.push(format!("#{hex}"));
                }
            }
        }
        for func in ["rgb(", "rgba(", "hsl(", "hsla("] {
            if content.contains(func) {
                offenders.push(func.to_string());
            }
        }
        assert!(
            offenders.is_empty(),
            "主题块外出现字面量颜色: {offenders:?}"
        );
    }

    #[test]
    fn prune_removes_only_stale_render_artifacts() {
        let dir = tempfile::tempdir().expect("tempdir");
        let stale = dir.path().join("gg-render-old.html");
        let keep = dir.path().join("keep.txt");
        fs::write(&stale, "old").expect("写旧文件");
        fs::write(&keep, "keep").expect("写无关文件");
        prune_stale_render_files(dir.path(), Duration::ZERO);
        assert!(!stale.exists() && keep.exists());
        let fresh = dir.path().join("gg-render-new.html");
        fs::write(&fresh, "new").expect("写新文件");
        prune_stale_render_files(dir.path(), STALE_RENDER_MAX_AGE);
        assert!(fresh.exists());
    }
}
