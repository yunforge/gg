use clap::FromArgMatches;
use gg_note::cli::Cli;
use std::process::ExitCode;

fn main() -> ExitCode {
    // 先在 clap 解析前探测语言，让 `--help` / `--version` 也能本地化。
    // 这里不报配置错误：真正的错误由 `gg_note::run` 统一输出。
    let lang = gg_note::config::peek_language();

    let args = gg_note::cli::normalize_args(std::env::args_os().collect());
    let matches = gg_note::cli::command(lang).get_matches_from(args);
    let cli = match Cli::from_arg_matches(&matches) {
        Ok(cli) => cli,
        Err(err) => err.exit(),
    };

    match gg_note::run(cli, lang) {
        Ok(code) => code,
        Err(err) => {
            let error_lang = gg_note::config::peek_language();
            gg_note::utils::output::stderr_line(format_args!(
                "{}: {err:#}",
                error_lang.error_prefix()
            ));
            // 2 = 命令行用错（含 gg 自己的取值校验），1 = 运行时失败。
            // 判定规则见 gg_note::error 的模块注释。
            ExitCode::from(gg_note::error::exit_code_for(&err))
        }
    }
}
