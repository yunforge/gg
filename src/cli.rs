use crate::i18n::Language;
use clap::{Command, Parser, Subcommand};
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
    use clap::CommandFactory;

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
