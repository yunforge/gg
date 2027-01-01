//! 用户可见文案的唯一来源：中英文案成对声明，漏写一门语言会编译失败。

use serde::{Deserialize, Deserializer, Serialize};

/// 界面语言。强类型而非 `String`：配置写错语言会在反序列化阶段报错。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    Zh,
    En,
}

impl<'de> Deserialize<'de> for Language {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        Self::parse(&raw).ok_or_else(|| {
            serde::de::Error::custom(format!(
                "unknown language `{raw}`, expected zh or en (or aliases like zh-cn/en-us)"
            ))
        })
    }
}

impl Language {
    pub const ALL: [Language; 2] = [Language::Zh, Language::En];

    /// 宽松解析，用于命令行 `--lang` 输入。
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "zh" | "zh-cn" | "cn" | "chinese" => Some(Language::Zh),
            "en" | "en-us" | "english" => Some(Language::En),
            _ => None,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Language::Zh => "zh",
            Language::En => "en",
        }
    }
}

macro_rules! catalog {
    ($($name:ident($($arg:ident: $ty:ty),*) => ($zh:literal, $en:literal);)*) => {
        $(
            pub fn $name(self $(, $arg: $ty)*) -> String {
                match self {
                    Language::Zh => format!($zh $(, $arg = $arg)*),
                    Language::En => format!($en $(, $arg = $arg)*),
                }
            }
        )*
    };
}

impl Language {
    catalog! {
        saved_editor_config() => ("已保存编辑器配置。", "Editor configuration saved.");
        browser_and_edit_conflict() => ("`--browser` 与 `--edit` 不能同时使用，请只指定一个", "`--browser` and `--edit` cannot be used together; pick one");
        output_flag_needs_query(flag: &str, command: &str) => ("`{flag}` 只对查询有效，不能与 `{command}` 一起使用；请写成 `gg {flag} <命令>`", "`{flag}` only applies to a query, so it cannot be used with `{command}`; use `gg {flag} <command>`");
        set_editor_unusable(reason: &str) => ("编辑器不可用（{reason}），配置已保存；`gg -e` 会回退到系统默认编辑器", "Editor is not usable ({reason}); the config was saved and `gg -e` will fall back to the system default");
        saved_language_config() => ("已保存语言配置。", "Language configuration saved.");
        invalid_language(raw: &str) => ("无效的语言选项: {raw}，请使用 zh 或 en", "Invalid language option: {raw}. Use zh or en.");
        first_run_header() => ("首次使用 gg，请选择显示语言 (Choose display language):", "Welcome to gg. Choose a display language:");
        first_run_option_zh() => ("  1) 中文 (zh)", "  1) 中文 (zh)");
        first_run_option_en() => ("  2) English (en)", "  2) English (en)");
        first_run_prompt() => ("请输入选项数字 [1]: ", "Enter option number [1]: ");
        first_run_default_note() => ("(已默认设置语言为中文，如需更改请使用 --lang 选项)", "(Defaulted to Chinese; run `gg --lang en` to change)");
        invalid_input() => ("无效输入，请重新输入。", "Invalid input, please try again.");
        yes_no_retry() => ("请输入 y 或 n。", "Please answer y or n.");
        note_not_found(command: &str) => ("未找到命令 `{command}`，", "No notes for `{command}`, ");
        did_you_mean(list: &str) => ("推荐:\n{list}", "recommend:\n{list}");
        note_not_found_alone(command: &str) => ("未找到命令 `{command}`。", "No notes for `{command}`.");
        note_saved(path: &str) => ("已保存笔记: {path}", "Notes saved: {path}");
        note_ready_hint(command: &str) => ("用 `gg {command}` 查看", "View it with `gg {command}`");
        notes_skipped(count: &str) => ("有 {count} 个条目无法读取，已跳过（用 GG_DEBUG=1 查看详情）。", "{count} entries could not be read and were skipped (set GG_DEBUG=1 for details).");
        note_removed(path: &str) => ("已删除笔记: {path}", "Note removed: {path}");
        ask_remove_note(commands: &str) => ("删除命令 `{commands}` 的笔记？", "Delete the notes for `{commands}`?");
        remove_cancelled() => ("已取消删除。", "Removal cancelled.");
        remove_needs_confirmation() => ("非交互终端：删除不可逆，已跳过（请在交互终端执行，或加 --yes 明确授权）。", "Non-interactive terminal: removal is irreversible and was skipped (run interactively, or pass --yes).");
        remove_hint_git(repo: &str) => ("提示: {repo} 是 git 仓库，可用 `git -C {repo} restore <文件>` 找回。", "Hint: {repo} is a git repository; recover with `git -C {repo} restore <file>`.");
        save_skipped() => ("已跳过保存。", "Save skipped.");
        ai_disabled() => ("已配置 ai_provider = \"none\"，AI 回退已关闭。", "ai_provider = \"none\": AI fallback is disabled.");
        ai_skipped_non_interactive() => ("非交互终端，已跳过 AI 回退（设置 ask_before_ai = false 可强制启用）。", "Non-interactive terminal: skipped AI fallback (set ask_before_ai = false to force it).");
        ai_progress(command: &str) => ("正在生成 `{command}` 的笔记", "Generating notes for `{command}`");
        ai_timeout(seconds: u64) => ("AI 在 {seconds} 秒内未返回，已终止进程（可调整 ai_timeout_seconds，设为 0 表示不限制）。", "AI did not return within {seconds}s and was terminated (tune ai_timeout_seconds; 0 disables the limit).");
        ai_tool_missing(tool: &str) => ("未找到 AI 命令行工具 `{tool}`，已跳过 AI 回退（可用 ai_provider 或 ai_command 配置）。", "AI command `{tool}` not found, skipped AI fallback (configure ai_provider or ai_command).");
        ai_command_unusable(tool: &str, reason: &str) => ("AI 命令行工具 `{tool}` 不可用：{reason}（已跳过 AI 回退，可用 ai_provider 或 ai_command 配置）", "AI command `{tool}` is unusable: {reason} (skipped AI fallback; configure ai_provider or ai_command)");
        ask_generate_note() => ("可尝试生成该笔记。是否继续查询？", "Generate this note?");
        ai_cancelled() => ("已取消 AI 查询。", "AI query cancelled.");
        ask_save_note() => ("是否保存这份 AI 生成笔记到本地？", "Save the AI-generated note locally?");
        ai_failed(detail: &str) => ("AI 调用失败: {detail}", "AI invocation failed: {detail}");
        ai_empty_output() => ("AI 返回了空内容。", "AI returned empty content.");
        ai_output_not_utf8() => ("AI 输出不是合法的 UTF-8。", "AI output is not valid UTF-8.");
        glow_failed(err: &str) => ("glow 渲染失败（{err}），已回退为原始 Markdown 输出。", "glow rendering failed ({err}); falling back to raw Markdown.");
        glow_not_found(bin: &str) => ("未找到 glow 可执行文件 `{bin}`，请先安装 glow 或设置 GG_GLOW_BIN", "glow binary `{bin}` not found; install glow or set GG_GLOW_BIN");
        browser_open_failed(path: &str, err: &str) => ("无法用浏览器打开 {path}: {err}", "Failed to open {path} in a browser: {err}");
        opener_target_browser() => ("浏览器", "browser");
        opener_target_editor() => ("编辑器", "editor");
        no_opener_found(target: &str, tried: &str) => ("未找到可用的{target}程序。已尝试: {tried}。请安装 xdg-utils 或在配置中指定。", "No usable {target} found. Tried: {tried}. Install xdg-utils or set an explicit program.");
        opener_launch_failed(target: &str, path: &str) => ("启动{target}失败: {path}", "Failed to launch the {target} for {path}");
        wsl_opener_failed(target: &str, tried: &str) => ("WSL 无法打开 Windows {target}。已尝试: {tried}。\n建议: 1) 确认 WSL 互操作已开启; 2) 将 /mnt/c/Windows/System32 加入 PATH; 3) 安装 wslu 并确保 wslview 可用。", "WSL could not open a Windows {target}. Tried: {tried}.\nSuggestions: 1) enable WSL interop; 2) add /mnt/c/Windows/System32 to PATH; 3) install wslu so wslview is available.");
        configured_editor_missing(editor: &str) => ("配置的编辑器 `{editor}` 不存在，尝试系统默认编辑器。", "Configured editor `{editor}` not found; falling back to the system default.");
        env_editor_missing(editor: &str) => ("环境变量指定的编辑器 `{editor}` 不存在，尝试系统默认编辑器。", "Editor `{editor}` from environment not found; falling back to the system default.");
        editor_launch_failed(editor: &str) => ("编辑器 `{editor}` 执行失败，未回退到其他编辑器", "editor `{editor}` failed; not falling back to another editor");
        no_editor_found() => ("未找到可用的编辑器。请设置 GG_EDITOR/EDITOR/VISUAL，或安装 nvim/vim/helix/nano。", "No usable editor found. Set GG_EDITOR/EDITOR/VISUAL or install nvim/vim/helix/nano.");
        terminal_editor_needs_terminal() => ("非交互终端：不会自动启动终端编辑器（nvim/vim 这类需要终端）。请在交互终端中执行，或用 `--set-editor` 指定无需终端的编辑器", "Non-interactive terminal: not starting a terminal editor (nvim/vim need a TTY). Run in an interactive terminal, or set an editor that does not need one with `--set-editor`");
        error_prefix() => ("错误", "Error");
        note_command_empty() => ("命令名不能为空", "Command name cannot be empty");
        note_command_has_whitespace() => ("命令名不能含空格；多词命令请用连字符命名笔记，例如 `git-log.md` 对应 `gg git-log`", "Command names cannot contain spaces; name multi-word notes with hyphens, e.g. `git-log.md` for `gg git-log`");
        note_command_has_path_chars() => ("命令名不能包含 `/`、`\\`、`:` 等路径字符，也不能包含 `*`、`?`、`<`、`>`、`|`、双引号（Windows 文件名非法字符）", "Command name contains unsupported path characters, or characters Windows forbids in file names");
        note_command_is_reserved(name: &str) => ("`{name}` 是系统保留设备名（如 CON、NUL、COM1），不能作为笔记名", "`{name}` is a reserved device name (e.g. CON, NUL, COM1) and cannot be used as a note name");
        note_read_failed(path: &str) => ("无法读取笔记文件: {path}", "Failed to read note file: {path}");
        note_write_failed(path: &str) => ("无法写入笔记: {path}", "Failed to write note: {path}");
        note_create_failed(path: &str) => ("无法新建笔记: {path}", "Failed to create note: {path}");
        note_remove_failed(path: &str) => ("无法删除笔记: {path}", "Failed to remove note: {path}");
        notes_dir_create_failed(path: &str) => ("无法创建笔记目录: {path}", "Failed to create notes directory: {path}");
        notes_dir_read_failed(path: &str) => ("无法读取笔记目录: {path}", "Failed to read notes directory: {path}");
        config_read_failed(path: &str) => ("无法读取配置文件: {path}", "Failed to read the config file: {path}");
        config_parse_failed(path: &str) => ("无法解析配置文件: {path}", "Failed to parse the config file: {path}");
        config_write_failed(path: &str) => ("无法写入配置文件: {path}", "Failed to write the config file: {path}");
        config_dir_create_failed(path: &str) => ("无法创建配置目录: {path}", "Failed to create the config directory: {path}");
        config_serialize_failed() => ("无法序列化配置", "Failed to serialize the config");
        config_dir_unknown() => ("无法确定系统配置目录", "Cannot determine the system config directory");
        stdout_write_failed() => ("无法写入标准输出", "Failed to write to stdout");
        temp_dir_create_failed(path: &str) => ("无法创建临时目录: {path}", "Failed to create the temporary directory: {path}");
        temp_file_create_failed() => ("无法创建临时文件", "Failed to create the temporary file");
        temp_file_write_failed(path: &str) => ("无法写入临时文件: {path}", "Failed to write the temporary file: {path}");
        temp_file_flush_failed(path: &str) => ("无法刷新临时文件: {path}", "Failed to flush the temporary file: {path}");
        temp_file_keep_failed() => ("无法保留临时文件", "Failed to keep the temporary file");
        program_spawn_failed(program: &str) => ("无法启动 `{program}`", "Failed to start `{program}`");
        program_invoke_failed(program: &str) => ("无法调用 `{program}`", "Failed to invoke `{program}`");
        glow_wait_failed() => ("无法等待 glow 退出", "Failed to wait for glow to exit");
        glow_stdin_write_failed(err: &str) => ("写入 stdin 失败: {err}", "Failed to write to stdin: {err}");
        glow_exit_code(status: &str, detail: &str) => ("glow 退出码 {status}（参数: -）{detail}", "glow exited with {status} (stdin mode) {detail}");
        glow_file_exit_code(status: &str, path: &str) => ("glow 退出码 {status}（文件: {path}）", "glow exited with {status} (file: {path})");
        glow_modes_failed(stdin_err: &str, file_err: &str) => ("stdin 模式失败：{stdin_err}; 文件模式失败：{file_err}", "stdin mode failed: {stdin_err}; file mode failed: {file_err}");
        ai_disabled_generation() => ("AI 回退已关闭", "AI fallback is disabled");
        prompt_read_failed(path: &str) => ("无法读取提示词文件: {path}", "Failed to read the prompt file: {path}");
        ai_wait_failed() => ("无法等待 AI 命令退出", "Failed to wait for the AI command to exit");
        ai_exit_code(code: &str) => ("退出码 {code}", "exit code {code}");
        ai_exit_code_with_stderr(code: &str, stderr: &str) => ("退出码 {code}: {stderr}", "exit code {code}: {stderr}");
        editor_exit_code(code: &str) => ("编辑器退出码 {code}", "editor exited with {code}");
        remove_needs_a_target() => ("需要指定至少一个要删除的命令名", "At least one command name to remove is required");
        search_keyword_empty() => ("搜索关键词不能为空（例如 `gg search grep`）", "Search keyword cannot be empty (e.g. `gg search grep`)");
        notes_dir_empty() => ("笔记目录不能为空", "Notes directory cannot be empty");
        note_command_has_control_chars() => ("命令名不能包含控制字符", "Command names cannot contain control characters");
        search_no_match_name(keyword: &str) => ("没有名称匹配 `{keyword}` 的笔记（可加 `-c` 搜索正文）", "No note name matches `{keyword}` (add `-c` to search note bodies)");
        search_no_match_content(keyword: &str) => ("笔记正文中没有匹配 `{keyword}` 的内容", "No note body matches `{keyword}`");
        help_print_failed() => ("无法输出帮助信息", "Failed to print help");
        unknown_language_choice(choice: &str) => ("无法识别语言选项: {choice}", "Unrecognized language option: {choice}");
        program_empty() => ("可执行命令不能为空", "Executable command cannot be empty");
        program_not_found(name: &str) => ("未找到可执行文件 `{name}`，请确认已安装或改用绝对路径", "Executable `{name}` not found; install it or use an absolute path");
        command_line_split_failed(spec: &str) => ("无法解析可执行命令 `{spec}`，请检查引号是否配对", "Cannot parse executable command `{spec}`; check that quotes are balanced");
        ai_command_empty() => ("AI 命令行不能为空", "AI command line cannot be empty");
        ai_command_prompt_as_program() => ("`{{prompt}}` 不能出现在可执行文件名中，请把可执行文件写在占位符之前", "`{{prompt}}` cannot appear in the executable name; put the executable before the placeholder");
        ai_output_too_large(limit_mb: u64) => ("AI 输出过大（超过 {limit_mb} MiB 限制）", "AI output is too large (exceeds the {limit_mb} MiB limit)");
        ai_command_head_parse_failed(head: &str, placeholder: &str) => ("无法解析 `{head}`（`{placeholder}` 之前的命令）", "Cannot parse `{head}` (the command before `{placeholder}`)");
        ai_command_tail_parse_failed(tail: &str, placeholder: &str) => ("无法解析 `{tail}`（`{placeholder}` 之后的参数）", "Cannot parse `{tail}` (the arguments after `{placeholder}`)");
        ai_resolve_failed(spec: &str) => ("无法定位 AI 命令行工具（ai_command / ai_provider 的实际命令为 `{spec}`）", "Cannot locate the AI command-line tool (ai_command / ai_provider resolves to `{spec}`)");
        ai_pipe_missing(stream: &str) => ("无法获取 AI 命令的 {stream} 管道", "Cannot capture the AI command's {stream} pipe");
        ai_output_read_failed() => ("无法读取 AI 输出", "Failed to read the AI output");
        ai_reader_thread_failed() => ("读取 AI 输出时线程异常退出", "The thread reading the AI output terminated abnormally");
        cli_about() => ("像 man 一样查询你自己的命令笔记", "Query your own command notes like man");
        cli_usage_heading() => ("用法", "Usage");
        cli_heading_commands() => ("命令", "Commands");
        cli_heading_arguments() => ("参数", "Arguments");
        cli_heading_options() => ("选项", "Options");
        cli_arg_notes_dir() => ("指定笔记目录（优先级高于 GG_NOTES_DIR）", "Override the notes directory (takes precedence over GG_NOTES_DIR)");
        cli_arg_browser() => ("在浏览器中打开 Markdown 而非终端", "Open the Markdown in a browser instead of the terminal");
        cli_arg_edit() => ("在默认编辑器中打开该笔记进行编辑", "Open the note in your editor");
        cli_arg_set_editor() => ("设置默认编辑器并保存到配置", "Set the default editor and save it to the config");
        cli_arg_yes() => ("对所有询问自动回答「是」（含 AI 生成、保存与删除的确认）", "Answer yes to every prompt (AI generation, saving and removal confirmations)");
        cli_arg_lang() => ("设置显示语言 (zh/en) 并保存到配置", "Set the display language (zh/en) and save it to the config");
        cli_arg_help() => ("打印帮助信息", "Print help");
        cli_arg_version() => ("打印版本", "Print version");
        cli_cmd_rm() => ("删除指定命令的笔记（不可逆，会先确认）", "Delete the notes for the given commands (irreversible; asks first)");
        cli_cmd_rm_command() => ("要删除的命令名，可给多个", "Command name(s) to delete; more than one is allowed");
        cli_cmd_show() => ("查询指定命令的笔记（用于被同名子命令占用的命令名，如 rm）", "Show the note for a command (for names shadowed by subcommands, e.g. rm)");
        cli_cmd_show_command() => ("命令名", "Command name");
        cli_cmd_list() => ("列出所有笔记命令", "List all note commands");
        cli_cmd_search() => ("按文件名搜索笔记命令", "Search note commands by file name");
        cli_cmd_search_keyword() => ("搜索关键词", "Keyword to search for");
        cli_arg_search_content() => ("搜索笔记正文而非文件名", "Search note bodies instead of file names");
        note_created(path: &str) => ("已新建空笔记: {path}", "Created an empty note: {path}");
        cli_cmd_help() => ("打印此帮助信息或指定子命令的帮助", "Print this message or the help of the given subcommand(s)");
    }
}
