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
use crate::utils::eprintln_safe;
use crate::utils::output;
use crate::utils::{layout, spinner};
use anyhow::{Context, Result};
use std::collections::HashSet;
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
    let mut config = AppConfig::load(lang)?;
    let requested_lang = match parts.lang.as_deref() {
        Some(raw) => Some(
            Language::parse(raw)
                .ok_or_else(|| error::usage(config.language().invalid_language(raw)))?,
        ),
        None => None,
    };
    let effective_lang = requested_lang.unwrap_or(config.language());
    validate_output_flags(&parts, effective_lang)?;
    let notes_dir =
        config::resolve_notes_dir(parts.notes_dir, config.notes_dir.as_deref(), effective_lang)?;
    validate_action(&parts.action, effective_lang)?;
    let config_only = matches!(parts.action, Action::None)
        && (parts.set_editor.is_some() || parts.lang.is_some());

    // 先应用 `--lang` 再应用 `--set-editor`：两条确认信息都用本次要求的语言。
    if let Some(chosen) = requested_lang {
        config.language = Some(chosen);
        config.save(chosen)?;
        eprintln_safe!("{}", chosen.saved_language_config());
    }
    if let Some(raw_editor) = parts.set_editor {
        let editor = raw_editor.trim();
        if editor.is_empty() {
            config.editor = None;
            config.save(effective_lang)?;
            eprintln_safe!("{}", config.language().saved_editor_config());
        } else {
            let problem = editor::spec_problem(editor, effective_lang);
            config.editor = Some(editor.to_string());
            config.save(effective_lang)?;
            eprintln_safe!("{}", config.language().saved_editor_config());
            if let Some(reason) = problem {
                eprintln_safe!("{}", config.language().set_editor_unusable(&reason));
            }
        }
    }
    if config_only {
        return Ok(ExitCode::SUCCESS);
    }

    if config.is_first_run() {
        // 语言选择之前尚无最终语言，引导提示器只用于读取选择。
        let bootstrap = ConsolePrompter::new(Language::default());
        if bootstrap.is_interactive() {
            let chosen = ask_language(&bootstrap)?;
            config.language = Some(chosen);
            config.save(chosen)?;
            eprintln_safe!("{}", chosen.saved_language_config());
        } else {
            default_first_run(&mut config);
        }
    }
    let lang = config.language();
    // 必须在首次运行确定语言后构造，后续确认提示才能使用最终语言。
    let prompter = ConsolePrompter::new(lang);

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
            eprintln_safe!("{message}");
            Ok(ExitCode::from(EXIT_NOTE_NOT_FOUND))
        }
        Action::Query(command) => {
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
            print_help(lang)?;
            Ok(ExitCode::SUCCESS)
        }
    }
}

fn validate_action(action: &Action, lang: Language) -> Result<()> {
    match action {
        Action::Query(command) => notes::validate_command_name(command, lang),
        Action::Search { keyword, .. } => {
            if keyword.trim().is_empty() {
                Err(error::usage(lang.search_keyword_empty()))
            } else {
                Ok(())
            }
        }
        Action::Remove(commands) => {
            if commands.is_empty() {
                return Err(error::usage(lang.remove_needs_a_target()));
            }
            for command in commands {
                notes::validate_command_name(command, lang)?;
            }
            Ok(())
        }
        Action::List | Action::None => Ok(()),
    }
}

fn default_first_run(config: &mut AppConfig) {
    if config.is_first_run() {
        let lang = config.language();
        config.language = Some(lang);
        if config.save(lang).is_ok() {
            eprintln_safe!("{}", lang.first_run_default_note());
        } else {
            debug_log!("app::default_first_run: 保存默认语言配置失败");
        }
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
        let rendered = layout::format_columns(commands, layout::terminal_width());
        return output::write_text(stdout.lock(), &rendered, lang);
    }
    output::write_lines(stdout.lock(), commands.to_vec(), lang)
}

/// 扫描时被跳过的条目必须让用户看到，否则会误以为列表是完整的。
fn warn_skipped(skipped: &[notes::Skipped], lang: Language) {
    if skipped.is_empty() {
        return;
    }
    eprintln_safe!("{}", lang.notes_skipped(&skipped.len().to_string()));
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
    let mut targets: Vec<(String, Vec<PathBuf>)> = Vec::new();
    let mut missing: Vec<String> = Vec::new();
    let mut seen = HashSet::new();
    for command in commands {
        if !seen.insert(command.as_str()) {
            continue;
        }
        notes::validate_command_name(command, lang)?;
        let paths = notes::resolve_note_paths(notes_dir, command);
        if paths.is_empty() {
            missing.push(command.clone());
        } else {
            targets.push((command.clone(), paths));
        }
    }
    for command in &missing {
        eprintln_safe!("{}", lang.note_not_found_alone(command));
    }
    if targets.is_empty() {
        return Ok(EXIT_NOTE_NOT_FOUND);
    }
    if !assume_yes {
        if !prompter.is_interactive() {
            eprintln_safe!("{}", lang.remove_needs_confirmation());
            return Ok(EXIT_NOTE_NOT_FOUND);
        }
        let names = targets
            .iter()
            .map(|(command, _)| command.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        // 默认否定：删除不可逆，直接回车不该删掉东西。
        if !prompter.confirm(&lang.ask_remove_note(&names), false)? {
            eprintln_safe!("{}", lang.remove_cancelled());
            return Ok(EXIT_NOTE_NOT_FOUND);
        }
    }
    let mut removed_any = false;
    for (command, paths) in &targets {
        let mut removed_command = false;
        for path in paths {
            if notes::remove_note_file(path, lang)? {
                removed_command = true;
                removed_any = true;
                eprintln_safe!("{}", lang.note_removed(&path.display().to_string()));
            }
        }
        if !removed_command {
            eprintln_safe!("{}", lang.note_not_found_alone(command));
        }
    }
    if !removed_any {
        return Ok(EXIT_NOTE_NOT_FOUND);
    }
    if let Some(repo) = enclosing_git_repository(notes_dir) {
        eprintln_safe!("{}", lang.remove_hint_git(&repo.display().to_string()));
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
        .find(|dir| dir.join(".git").exists())
        .map(Path::to_path_buf)
}

fn ask_language(prompter: &ConsolePrompter) -> Result<Language> {
    let bootstrap = Language::default();
    eprintln_safe!("{}", bootstrap.first_run_header());
    eprintln_safe!("{}", bootstrap.first_run_option_zh());
    eprintln_safe!("{}", bootstrap.first_run_option_en());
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
                eprintln_safe!("{}", lang.note_created(&ensured.path.display().to_string()));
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
        eprintln_safe!("{}", miss_message(command, &suggestions, lang));
        self.ai_fallback(command, options)
    }

    fn ai_fallback(&self, command: &str, options: QueryOptions) -> Result<u8> {
        let lang = self.config.language();
        if matches!(self.config.ai_invocation(), AiInvocation::Disabled) {
            eprintln_safe!("{}", lang.ai_disabled());
            return Ok(EXIT_NOTE_NOT_FOUND);
        }
        if let Err(err) = self.generator.check_available() {
            debug_log!("app::ai_fallback: {err:#}");
            eprintln_safe!(
                "{}",
                lang.ai_command_unusable(&self.generator.description(), &format!("{err:#}"))
            );
            return Ok(EXIT_NOTE_NOT_FOUND);
        }
        // 非交互场景默认不得静默调用 AI；`ask_before_ai = false` 或 `--yes` 显式授权。
        if self.config.ask_before_ai && !options.assume_yes {
            if !self.prompter.is_interactive() {
                eprintln_safe!("{}", lang.ai_skipped_non_interactive());
                return Ok(EXIT_NOTE_NOT_FOUND);
            }
            if !self.prompter.confirm(&lang.ask_generate_note(), true)? {
                eprintln_safe!("{}", lang.ai_cancelled());
                return Ok(EXIT_NOTE_NOT_FOUND);
            }
        }
        debug_log!("app::ai_fallback: 为 `{command}` 生成笔记");
        let label = lang.ai_progress(command);
        let mut spinner =
            spinner::Spinner::start(label.clone(), spinner::stderr_supports_animation());
        if !spinner.is_active() {
            eprintln_safe!("{label}");
        }
        let result = self
            .generator
            .generate(command, &self.config.ai_note_language);
        spinner.stop();
        let generated = result?;
        match self.save_decision(options)? {
            SaveDecision::Save => {
                let path = notes::write_note(self.notes_dir, command, &generated, lang)?;
                eprintln_safe!("{}", lang.note_saved(&path.display().to_string()));
                eprintln_safe!("{}", lang.note_ready_hint(command));
                Ok(0)
            }
            SaveDecision::Skip => {
                eprintln_safe!("{}", lang.save_skipped());
                self.renderer.render(&generated, options.target, command)?;
                Ok(0)
            }
            SaveDecision::RefuseNonInteractive => {
                eprintln_safe!("{}", lang.save_needs_confirmation());
                self.renderer.render(&generated, options.target, command)?;
                Ok(EXIT_NOTE_NOT_FOUND)
            }
        }
    }

    /// 落盘决策：`--yes` 视为对所有询问回答「是」；未启用询问则按 `auto_save_ai`。
    /// 启用了保存前确认但处于非交互终端时，视为拒绝保存。
    fn save_decision(&self, options: QueryOptions) -> Result<SaveDecision> {
        if !self.config.ask_before_save {
            return Ok(self.default_save_decision());
        }
        if options.assume_yes {
            return Ok(SaveDecision::Save);
        }
        if !self.prompter.is_interactive() {
            return Ok(SaveDecision::RefuseNonInteractive);
        }
        let confirmed = self.prompter.confirm(
            &self.config.language().ask_save_note(),
            self.config.auto_save_ai,
        )?;
        Ok(if confirmed {
            SaveDecision::Save
        } else {
            SaveDecision::Skip
        })
    }

    fn default_save_decision(&self) -> SaveDecision {
        if self.config.auto_save_ai {
            SaveDecision::Save
        } else {
            SaveDecision::Skip
        }
    }
}

enum SaveDecision {
    Save,
    Skip,
    RefuseNonInteractive,
}
