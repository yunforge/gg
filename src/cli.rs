use crate::i18n::Language;
use clap::{ArgAction, Command, CommandFactory, Parser, Subcommand};
use std::ffi::OsString;
use std::path::PathBuf;

#[derive(Debug, Parser)]
#[command(name = "gg", version, about = "Query your own command notes like man")]
pub struct Cli {
    #[arg(long, global = true, value_name = "DIR")]
    pub notes_dir: Option<PathBuf>,

    #[arg(short, long, global = true)]
    pub browser: bool,

    #[arg(short = 'e', long, global = true)]
    pub edit: bool,

    #[arg(long, global = true, value_name = "EDITOR")]
    pub set_editor: Option<String>,

    #[arg(long, global = true, value_name = "LANG")]
    pub lang: Option<String>,

    /// Answer yes to every prompt
    #[arg(short = 'y', long, global = true)]
    pub yes: bool,

    #[command(subcommand)]
    pub command: Option<Commands>,
}

#[derive(Debug, Subcommand)]
pub enum Commands {
    List,
    /// Delete the notes for the given commands
    Rm {
        #[arg(value_name = "COMMAND", num_args = 1.., required = true)]
        commands: Vec<String>,
    },
    /// Show the note for a command (escape hatch for shadowed names)
    Show {
        #[arg(value_name = "COMMAND")]
        command: String,
    },
    Search {
        #[arg(value_name = "KEYWORD")]
        keyword: String,

        /// Search note bodies instead of file names
        #[arg(short = 'c', long)]
        content: bool,
    },
    #[command(external_subcommand)]
    Query(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Query(String),
    List,
    Search { keyword: String, content: bool },
    Remove(Vec<String>),
    None,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliParts {
    pub notes_dir: Option<PathBuf>,
    pub browser: bool,
    pub edit: bool,
    pub set_editor: Option<String>,
    pub lang: Option<String>,
    pub yes: bool,
    pub action: Action,
}

impl Cli {
    pub fn into_parts(self) -> CliParts {
        let action = match self.command {
            Some(Commands::List) => Action::List,
            Some(Commands::Rm { commands }) => Action::Remove(commands),
            Some(Commands::Show { command }) => Action::Query(command),
            Some(Commands::Search { keyword, content }) => Action::Search { keyword, content },
            Some(Commands::Query(args)) => Action::Query(args.join(" ")),
            None => Action::None,
        };
        CliParts {
            notes_dir: self.notes_dir,
            browser: self.browser,
            edit: self.edit,
            set_editor: self.set_editor,
            lang: self.lang,
            yes: self.yes,
            action,
        }
    }
}

/// clap 会把外部子命令之后的参数全部当作查询内容，导致 `gg ls -b` 之类的
/// 全局选项失效。这里把外部命令后的已知全局选项移到命令之前。
pub fn normalize_args(args: Vec<OsString>) -> Vec<OsString> {
    let globals = GlobalOptions::from_command();
    let mut index = 1;
    while index < args.len() {
        let Some(arg) = args[index].to_str() else {
            break;
        };
        if arg == "--" {
            return args;
        }
        if globals.is_value_option(arg) {
            if index + 1 < args.len() && args[index + 1].to_str() != Some("--") {
                index += 2;
                continue;
            }
            return args;
        }
        if globals.is_value_option_inline(arg) || globals.is_flag(arg) {
            index += 1;
            continue;
        }
        if arg.starts_with('-') && arg != "-" {
            return args;
        }
        break;
    }
    if index >= args.len() {
        return args;
    }
    let Some(candidate) = args[index].to_str() else {
        return args;
    };
    if matches!(candidate, "list" | "rm" | "show" | "search" | "help") {
        return args;
    }

    let mut moved = Vec::new();
    let mut remaining = Vec::new();
    let mut cursor = index + 1;
    let mut positional_only = false;
    while cursor < args.len() {
        if positional_only {
            remaining.push(args[cursor].clone());
            cursor += 1;
            continue;
        }
        let Some(arg) = args[cursor].to_str() else {
            remaining.push(args[cursor].clone());
            cursor += 1;
            continue;
        };
        if arg == "--" {
            positional_only = true;
            remaining.push(args[cursor].clone());
            cursor += 1;
            continue;
        }
        if globals.is_flag(arg) || globals.is_value_option_inline(arg) {
            moved.push(args[cursor].clone());
            cursor += 1;
            continue;
        }
        if globals.is_value_option(arg) {
            if cursor + 1 < args.len() && args[cursor + 1].to_str() != Some("--") {
                moved.push(args[cursor].clone());
                moved.push(args[cursor + 1].clone());
                cursor += 2;
            } else {
                remaining.push(args[cursor].clone());
                cursor += 1;
            }
            continue;
        }
        remaining.push(args[cursor].clone());
        cursor += 1;
    }
    if moved.is_empty() {
        return args;
    }
    let mut result = Vec::with_capacity(args.len());
    result.extend(args[..index].iter().cloned());
    result.extend(moved);
    result.push(args[index].clone());
    result.extend(remaining);
    result
}

/// 可移到子命令之前的全局选项集合，直接从 clap 的参数定义推导，避免两处维护。
struct GlobalOptions {
    value_longs: Vec<String>,
    flag_longs: Vec<String>,
    flag_shorts: Vec<char>,
}

impl GlobalOptions {
    fn from_command() -> Self {
        let mut cmd = Cli::command();
        cmd.build();
        let mut options = Self {
            value_longs: Vec::new(),
            flag_longs: Vec::new(),
            flag_shorts: Vec::new(),
        };
        for arg in cmd.get_arguments() {
            // 自动生成的 help/version 参数不是 global，但同样需要移到外部子命令之前。
            let movable = arg.is_global_set()
                || matches!(
                    arg.get_action(),
                    ArgAction::Help
                        | ArgAction::HelpShort
                        | ArgAction::HelpLong
                        | ArgAction::Version
                );
            if !movable {
                continue;
            }
            let takes_value = arg.get_action().takes_values();
            if let Some(long) = arg.get_long() {
                let name = format!("--{long}");
                if takes_value {
                    options.value_longs.push(name);
                } else {
                    options.flag_longs.push(name);
                }
            }
            if !takes_value && let Some(short) = arg.get_short() {
                options.flag_shorts.push(short);
            }
        }
        options
    }

    fn is_value_option(&self, arg: &str) -> bool {
        self.value_longs.iter().any(|long| long == arg)
    }

    fn is_value_option_inline(&self, arg: &str) -> bool {
        self.value_longs.iter().any(|long| {
            arg.strip_prefix(long)
                .is_some_and(|rest| rest.starts_with('='))
        })
    }

    fn is_flag(&self, arg: &str) -> bool {
        if self.flag_longs.iter().any(|long| long == arg) {
            return true;
        }
        let Some(shorts) = arg.strip_prefix('-') else {
            return false;
        };
        !shorts.is_empty()
            && !shorts.starts_with('-')
            && shorts.chars().all(|ch| self.flag_shorts.contains(&ch))
    }
}

/// 本地化的分组标题；clap 要求 `&'static str`，故一次性泄漏几个短字符串。
struct Headings {
    usage: &'static str,
    commands: &'static str,
    arguments: &'static str,
    options: &'static str,
}

impl Headings {
    fn new(lang: Language) -> Self {
        Self {
            usage: lang.cli_usage_heading().leak(),
            commands: lang.cli_heading_commands().leak(),
            arguments: lang.cli_heading_arguments().leak(),
            options: lang.cli_heading_options().leak(),
        }
    }

    fn template(&self) -> String {
        format!(
            "{{about-with-newline}}\n{}: {{usage}}\n\n{{all-args}}{{after-help}}\n",
            self.usage
        )
    }
}

/// 按语言构造本地化的 clap 命令。
pub fn command(lang: Language) -> Command {
    let headings = Headings::new(lang);
    let mut cmd = Cli::command()
        .about(lang.cli_about())
        .help_template(headings.template())
        .subcommand_help_heading(headings.commands);

    for (id, help) in [
        ("notes_dir", lang.cli_arg_notes_dir()),
        ("browser", lang.cli_arg_browser()),
        ("edit", lang.cli_arg_edit()),
        ("set_editor", lang.cli_arg_set_editor()),
        ("lang", lang.cli_arg_lang()),
        ("yes", lang.cli_arg_yes()),
    ] {
        cmd = cmd.mut_arg(id, |arg| {
            arg.help(help.clone()).help_heading(headings.options)
        });
    }

    for (name, about) in [
        ("list", lang.cli_cmd_list()),
        ("rm", lang.cli_cmd_rm()),
        ("show", lang.cli_cmd_show()),
        ("search", lang.cli_cmd_search()),
    ] {
        cmd = cmd.mut_subcommand(name, |sub| {
            sub.about(about).help_template(headings.template())
        });
    }
    cmd = cmd
        .mut_subcommand("rm", |sub| {
            sub.mut_arg("commands", |arg| {
                arg.help(lang.cli_cmd_rm_command())
                    .help_heading(headings.arguments)
            })
        })
        .mut_subcommand("show", |sub| {
            sub.mut_arg("command", |arg| {
                arg.help(lang.cli_cmd_show_command())
                    .help_heading(headings.arguments)
            })
        })
        .mut_subcommand("search", |sub| {
            sub.mut_arg("keyword", |arg| {
                arg.help(lang.cli_cmd_search_keyword())
                    .help_heading(headings.arguments)
            })
            .mut_arg("content", |arg| {
                arg.help(lang.cli_arg_search_content())
                    .help_heading(headings.options)
            })
        });

    // `-h/--help`、`-V/--version` 与 `help` 子命令在 build 阶段注入，之后才能改文案。
    cmd.build();
    cmd = cmd
        .mut_arg("help", |arg| {
            arg.help(lang.cli_arg_help()).help_heading(headings.options)
        })
        .mut_arg("version", |arg| {
            arg.help(lang.cli_arg_version())
                .help_heading(headings.options)
        })
        .mut_subcommand("help", |sub| sub.about(lang.cli_cmd_help()));
    for name in ["list", "search", "rm", "show"] {
        cmd = cmd.mut_subcommand(name, |sub| {
            sub.mut_arg("help", |arg| {
                arg.help(lang.cli_arg_help()).help_heading(headings.options)
            })
        });
    }
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;

    fn normalize(args: &[&str]) -> Vec<String> {
        normalize_args(args.iter().map(OsString::from).collect())
            .into_iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn moves_global_options_after_external_command() {
        assert_eq!(normalize(&["gg", "ls", "-b"]), ["gg", "-b", "ls"]);
        assert_eq!(
            normalize(&["gg", "foo", "-y", "--lang", "en"]),
            ["gg", "-y", "--lang", "en", "foo"]
        );
        assert_eq!(
            normalize(&["gg", "--lang", "zh", "foo", "--browser"]),
            ["gg", "--lang", "zh", "--browser", "foo"]
        );
        assert_eq!(
            normalize(&["gg", "foo", "--lang=en"]),
            ["gg", "--lang=en", "foo"]
        );
        assert_eq!(normalize(&["gg", "list", "-b"]), ["gg", "list", "-b"]);
        assert_eq!(
            normalize(&["gg", "foo", "--", "-b"]),
            ["gg", "foo", "--", "-b"]
        );
        assert_eq!(
            normalize(&["gg", "--", "foo", "-b"]),
            ["gg", "--", "foo", "-b"]
        );
        assert_eq!(
            normalize(&["gg", "foo", "--unknown"]),
            ["gg", "foo", "--unknown"]
        );
        assert_eq!(normalize(&["gg", "foo", "--help"]), ["gg", "--help", "foo"]);
        assert_eq!(normalize(&["gg", "foo", "-V"]), ["gg", "-V", "foo"]);
        assert_eq!(normalize(&["gg", "foo", "-by"]), ["gg", "-by", "foo"]);
        assert_eq!(normalize(&["gg", "foo", "-c"]), ["gg", "foo", "-c"]);
    }
}
