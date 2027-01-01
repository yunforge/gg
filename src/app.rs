//! 应用编排层：解析配置 → 分派动作 → 组装依赖。

use crate::ai::AiNoteGenerator;
use crate::cli::{Action, Cli, CliParts};
use crate::config::{self, AiInvocation, AppConfig};
use crate::editor::{self, SystemEditor};
use crate::error;
use crate::i18n::Language;
use crate::notes;
use crate::prompt::ConsolePrompter;
use crate::render::{MarkdownRenderer, OutputTarget};
use crate::utils::debug_log;
use crate::utils::output;
use crate::utils::{layout, spinner};
use anyhow::{Context, Result};
use std::io::{self, IsTerminal};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const SUGGESTION_LIMIT: usize = 5;
/// 「没有产生任何结果」的退出码：查询未命中，或因缺少确认而未执行。
pub const EXIT_NOTE_NOT_FOUND: u8 = 3;

/// 未命中提示与相近建议：两条消息拼在同一行，只有建议列表换行。
fn miss_message(command: &str, suggestions: &[String], lang: Language) -> String {
    if suggestions.is_empty() {
        return lang.note_not_found_alone(command);
    }
    format!(
        "{}{}",
        lang.note_not_found(command),
        lang.did_you_mean(&suggestions.join(", "))
    )
}

pub fn run(cli: Cli, lang: Language) -> Result<ExitCode> {
    let parts = cli.into_parts();
    validate_output_flags(&parts, lang)?;
    let notes_dir = config::resolve_notes_dir(parts.notes_dir, lang)?;
    let mut config = AppConfig::load(lang)?;
    let config_only = matches!(parts.action, Action::None)
        && (parts.set_editor.is_some() || parts.lang.is_some());

    // 先应用 `--lang` 再应用 `--set-editor`：两条确认信息都用本次要求的语言。
    if let Some(raw) = parts.lang {
        let Some(chosen) = Language::parse(&raw) else {
            return Err(error::usage(config.language().invalid_language(&raw)));
        };
        config.language = Some(chosen);
        config.save(chosen)?;
        eprintln!("{}", chosen.saved_language_config());
    }
    if let Some(editor) = parts.set_editor {
        let problem = editor::spec_problem(&editor, lang);
        config.editor = Some(editor);
        config.save(lang)?;
        eprintln!("{}", config.language().saved_editor_config());
        if let Some(reason) = problem {
            eprintln!("{}", config.language().set_editor_unusable(&reason));
        }
    }
    if config_only {
        return Ok(ExitCode::SUCCESS);
    }

    let prompter = ConsolePrompter::new(config.language());
    if config.is_first_run() && prompter.is_interactive() {
        let chosen = ask_language(&prompter)?;
        config.language = Some(chosen);
        config.save(chosen)?;
        eprintln!("{}", chosen.saved_language_config());
    }
    let lang = config.language();

    match parts.action {
        Action::List => {
            let found = notes::scan_commands(&notes_dir, lang)?;
            warn_skipped(&found.skipped, lang);
            write_commands(&found.items, lang)?;
            Ok(ExitCode::SUCCESS)
        }
        Action::Remove(commands) => {
            let code = remove_notes(&notes_dir, &commands, &prompter, parts.yes, lang)?;
            Ok(ExitCode::from(code))
        }
        Action::Search { keyword, content } => {
            if keyword.trim().is_empty() {
                return Err(error::usage(lang.search_keyword_empty()));
            }
            let matched = if content {
                let found = notes::search_notes_by_content(&notes_dir, &keyword, lang)?;
                warn_skipped(&found.skipped, lang);
                let lines = found
                    .items
                    .iter()
                    .map(notes::ContentMatch::render)
                    .collect::<Vec<_>>();
                output::write_lines(io::stdout().lock(), lines, lang)?;
                !found.items.is_empty()
            } else {
                let found = notes::search_commands_by_name(&notes_dir, &keyword, lang)?;
                warn_skipped(&found.skipped, lang);
                write_commands(&found.items, lang)?;
                !found.items.is_empty()
            };
            // 无命中即「没有产生任何结果」，原因写 stderr，stdout 保持干净。
            if matched {
                return Ok(ExitCode::SUCCESS);
            }
            let message = if content {
                lang.search_no_match_content(&keyword)
            } else {
                lang.search_no_match_name(&keyword)
            };
            eprintln!("{message}");
            Ok(ExitCode::from(EXIT_NOTE_NOT_FOUND))
        }
        Action::Query(command) => {
            default_first_run(&mut config, lang);
            let renderer = MarkdownRenderer::new(lang);
            let editor = SystemEditor::from_config(&config);
            let generator = AiNoteGenerator::from_invocation(
                lang,
                config.ai_timeout(),
                &config.ai_invocation(),
            );
            let service = QueryService {
                notes_dir: &notes_dir,
                config: &config,
                renderer: &renderer,
                editor: &editor,
                generator: &generator,
                prompter: &prompter,
            };
            let options = QueryOptions {
                target: if parts.browser {
                    OutputTarget::Browser
                } else {
                    OutputTarget::Terminal
                },
                edit: parts.edit,
                assume_yes: parts.yes,
            };
            let code = service.query(&command, options)?;
            Ok(ExitCode::from(code))
        }
        Action::None => {
            default_first_run(&mut config, lang);
            print_help(lang)?;
            Ok(ExitCode::SUCCESS)
        }
    }
}

fn default_first_run(config: &mut AppConfig, lang: Language) {
    if config.is_first_run() {
        config.language = Some(lang);
        config.save(lang).ok();
        eprintln!("{}", lang.first_run_default_note());
    }
}

/// 校验只对查询有意义的输出选项；无动作时照常打印帮助，不报错。
fn validate_output_flags(parts: &CliParts, lang: Language) -> Result<()> {
    if parts.browser && parts.edit {
        return Err(error::usage(lang.browser_and_edit_conflict()));
    }
    let flag = if parts.edit {
        "--edit"
    } else if parts.browser {
        "--browser"
    } else {
        return Ok(());
    };
    let command = match &parts.action {
        Action::List => Some("list"),
        Action::Search { .. } => Some("search"),
        Action::Remove(_) => Some("rm"),
        Action::Query(_) | Action::None => None,
    };
    command.map_or(Ok(()), |command| {
        Err(error::usage(lang.output_flag_needs_query(flag, command)))
    })
}

/// clap 的 `print_help` 同样会在下游关闭管道时报错，这里一并吸收。
fn print_help(lang: Language) -> Result<()> {
    if let Err(err) = crate::cli::command(lang).print_help()
        && !output::is_broken_pipe(&err)
    {
        return Err(err).context(lang.help_print_failed());
    }
    Ok(())
}

/// 输出命令名列表：stdout 是终端时多列排版，管道与重定向仍为每行一条。
fn write_commands(commands: &[String], lang: Language) -> Result<()> {
    let stdout = io::stdout();
    if stdout.is_terminal() {
        let rendered = layout::format_columns(commands, terminal_width());
        return output::write_text(stdout.lock(), &rendered, lang);
    }
    output::write_lines(stdout.lock(), commands.to_vec(), lang)
}

/// 终端宽度：`COLUMNS` > 内核报告的真实尺寸 > 80；0 列视为无效。
fn terminal_width() -> usize {
    let columns = std::env::var("COLUMNS")
        .ok()
        .and_then(|value| value.trim().parse::<usize>().ok());
    let reported =
        terminal_size::terminal_size().map(|(terminal_size::Width(width), _)| usize::from(width));
    let usable = |width: usize| (width > 0).then_some(width);
    columns
        .and_then(usable)
        .or_else(|| reported.and_then(usable))
        .unwrap_or(80)
}

/// 扫描时被跳过的条目必须让用户看到，否则会误以为列表是完整的。
fn warn_skipped(skipped: &[notes::Skipped], lang: Language) {
    if skipped.is_empty() {
        return;
    }
    eprintln!("{}", lang.notes_skipped(&skipped.len().to_string()));
    for entry in skipped {
        debug_log!(
            "app::warn_skipped: 跳过 {} —— {}",
            entry.path.display(),
            entry.reason
        );
    }
}

/// 删除笔记：非交互终端下必须显式 `--yes` 才会执行。返回退出码。
fn remove_notes(
    notes_dir: &Path,
    commands: &[String],
    prompter: &ConsolePrompter,
    assume_yes: bool,
    lang: Language,
) -> Result<u8> {
    if commands.is_empty() {
        return Err(error::usage(lang.remove_needs_a_target()));
    }
    let mut targets: Vec<(String, PathBuf)> = Vec::new();
    let mut missing: Vec<String> = Vec::new();
    for command in commands {
        notes::validate_command_name(command, lang)?;
        let path = notes::note_path(notes_dir, command);
        if path.is_file() {
            targets.push((command.clone(), path));
        } else {
            missing.push(command.clone());
        }
    }
    for command in &missing {
        eprintln!("{}", lang.note_not_found_alone(command));
    }
    if targets.is_empty() {
        return Ok(EXIT_NOTE_NOT_FOUND);
    }
    if !assume_yes {
        if !prompter.is_interactive() {
            eprintln!("{}", lang.remove_needs_confirmation());
            return Ok(EXIT_NOTE_NOT_FOUND);
        }
        let names = targets
            .iter()
            .map(|(command, _)| command.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        // 默认否定：删除不可逆，直接回车不该删掉东西。
        if !prompter.confirm(&lang.ask_remove_note(&names), false)? {
            eprintln!("{}", lang.remove_cancelled());
            return Ok(EXIT_NOTE_NOT_FOUND);
        }
    }
    for (command, path) in &targets {
        notes::remove_note(notes_dir, command, lang)?;
        eprintln!("{}", lang.note_removed(&path.display().to_string()));
    }
    if let Some(repo) = enclosing_git_repository(notes_dir) {
        eprintln!("{}", lang.remove_hint_git(&repo.display().to_string()));
    }
    Ok(0)
}

/// 笔记目录位于 git 仓库内时返回仓库根，用于给出找回提示。
fn enclosing_git_repository(notes_dir: &Path) -> Option<PathBuf> {
    let start = notes_dir
        .canonicalize()
        .unwrap_or_else(|_| notes_dir.to_path_buf());
    start
        .ancestors()
        .filter(|dir| !dir.as_os_str().is_empty())
        .take(4)
        .find(|dir| dir.join(".git").exists())
        .map(Path::to_path_buf)
}

fn ask_language(prompter: &ConsolePrompter) -> Result<Language> {
    let bootstrap = Language::default();
    eprintln!("{}", bootstrap.first_run_header());
    eprintln!("{}", bootstrap.first_run_option_zh());
    eprintln!("{}", bootstrap.first_run_option_en());
    let chosen = prompter.choose(
        &bootstrap.first_run_prompt(),
        &["zh", "en"],
        &bootstrap.invalid_input(),
    )?;
    Language::parse(&chosen)
        .ok_or_else(|| anyhow::anyhow!("{}", bootstrap.unknown_language_choice(&chosen)))
}

#[derive(Debug, Clone, Copy)]
pub struct QueryOptions {
    pub target: OutputTarget,
    pub edit: bool,
    pub assume_yes: bool,
}

pub struct QueryService<'a> {
    notes_dir: &'a Path,
    config: &'a AppConfig,
    renderer: &'a MarkdownRenderer,
    editor: &'a SystemEditor,
    generator: &'a AiNoteGenerator,
    prompter: &'a ConsolePrompter,
}

impl QueryService<'_> {
    /// 返回退出码：命中/已生成/已编辑为 0，未命中或未确认生成/保存为 3。
    pub fn query(&self, command: &str, options: QueryOptions) -> Result<u8> {
        let lang = self.config.language();
        notes::validate_command_name(command, lang)?;
        if options.edit {
            let ensured = notes::ensure_note_file(self.notes_dir, command, lang)?;
            if ensured.created {
                eprintln!("{}", lang.note_created(&ensured.path.display().to_string()));
            }
            self.editor.open(&ensured.path)?;
            return Ok(0);
        }
        if let Some(markdown) = notes::read_note(self.notes_dir, command, lang)? {
            self.renderer.render(&markdown, options.target, command)?;
            return Ok(0);
        }
        let found = notes::scan_commands(self.notes_dir, lang)?;
        let suggestions = notes::suggest_commands(command, &found.items, SUGGESTION_LIMIT);
        eprintln!("{}", miss_message(command, &suggestions, lang));
        self.ai_fallback(command, options)
    }

    fn ai_fallback(&self, command: &str, options: QueryOptions) -> Result<u8> {
        let lang = self.config.language();
        if matches!(self.config.ai_invocation(), AiInvocation::Disabled) {
            eprintln!("{}", lang.ai_disabled());
            return Ok(EXIT_NOTE_NOT_FOUND);
        }
        if !self.generator.is_available() {
            eprintln!("{}", lang.ai_tool_missing(&self.generator.description()));
            return Ok(EXIT_NOTE_NOT_FOUND);
        }
        // 非交互场景默认不得静默调用 AI；`ask_before_ai = false` 或 `--yes` 显式授权。
        if self.config.ask_before_ai && !options.assume_yes {
            if !self.prompter.is_interactive() {
                eprintln!("{}", lang.ai_skipped_non_interactive());
                return Ok(EXIT_NOTE_NOT_FOUND);
            }
            if !self.prompter.confirm(&lang.ask_generate_note(), true)? {
                eprintln!("{}", lang.ai_cancelled());
                return Ok(EXIT_NOTE_NOT_FOUND);
            }
        }
        debug_log!("app::ai_fallback: 为 `{command}` 生成笔记");
        let label = lang.ai_progress(command);
        let mut spinner =
            spinner::Spinner::start(label.clone(), spinner::stderr_supports_animation());
        if !spinner.is_active() {
            eprintln!("{label}");
        }
        let result = self
            .generator
            .generate(command, &self.config.ai_note_language);
        spinner.stop();
        let generated = result?;
        if self.should_save(options)? {
            let path = notes::write_note(self.notes_dir, command, &generated, lang)?;
            eprintln!("{}", lang.note_saved(&path.display().to_string()));
            eprintln!("{}", lang.note_ready_hint(command));
        } else {
            eprintln!("{}", lang.save_skipped());
            self.renderer.render(&generated, options.target, command)?;
        }
        Ok(0)
    }

    /// 落盘决策：`--yes` 视为对所有询问回答「是」；未启用询问则按 `auto_save_ai`。
    fn should_save(&self, options: QueryOptions) -> Result<bool> {
        if !self.config.ask_before_save {
            return Ok(self.config.auto_save_ai);
        }
        if options.assume_yes {
            return Ok(true);
        }
        if !self.prompter.is_interactive() {
            return Ok(self.config.auto_save_ai);
        }
        self.prompter.confirm(
            &self.config.language().ask_save_note(),
            self.config.auto_save_ai,
        )
    }
}
