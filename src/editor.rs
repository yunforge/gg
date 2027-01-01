//! 打开编辑器：配置指定 > 环境变量 > 终端编辑器 > 系统默认。

use crate::i18n::Language;
use crate::utils::debug_log;
use crate::utils::eprintln_safe;
use crate::utils::platform::{self, OpenTarget};
use crate::utils::process::{Program, resolve_program, split_command_line};
use anyhow::{Context, Result, bail};
use std::env;
use std::path::Path;

/// 区分「编辑器没装」与「装了但执行失败」。
#[derive(Debug)]
enum EditorFailure {
    /// 无法定位可执行文件，可以安全地回退到下一个候选。
    NotInstalled(anyhow::Error),
    /// 命令字符串本身无法解析（如引号不配对），与「未安装」区分开提示。
    InvalidSpec(anyhow::Error),
    /// 编辑器确实运行过但以失败告终，此时不应再开第二个编辑器。
    RunFailed(anyhow::Error),
}

pub struct SystemEditor {
    configured: Option<String>,
    lang: Language,
}

impl SystemEditor {
    pub fn new(configured: Option<String>, lang: Language) -> Self {
        Self { configured, lang }
    }

    pub fn from_config(config: &crate::config::AppConfig) -> Self {
        Self::new(config.editor_spec().map(str::to_string), config.language())
    }

    pub fn open(&self, path: &Path) -> Result<()> {
        let env_spec = env_editor_spec();
        for (spec, from_config) in [
            (self.configured.as_deref(), true),
            (env_spec.as_deref(), false),
        ] {
            let Some(spec) = spec else {
                continue;
            };
            match try_editor(spec, path, self.lang) {
                Ok(()) => return Ok(()),
                Err(EditorFailure::NotInstalled(err)) => {
                    let message = if from_config {
                        self.lang.configured_editor_missing(spec)
                    } else {
                        self.lang.env_editor_missing(spec)
                    };
                    eprintln_safe!("{message}");
                    debug_log!("editor::open: `{spec}` 无法定位: {err:#}");
                }
                Err(EditorFailure::InvalidSpec(err)) => {
                    let message = if from_config {
                        self.lang.configured_editor_invalid(spec)
                    } else {
                        self.lang.env_editor_invalid(spec)
                    };
                    eprintln_safe!("{message}");
                    debug_log!("editor::open: `{spec}` 无法解析: {err:#}");
                }
                Err(EditorFailure::RunFailed(err)) => {
                    return Err(err).context(self.lang.editor_launch_failed(spec));
                }
            }
        }
        open_with_system_default(path, self.lang)
    }
}

/// 检查 `--set-editor` 的取值能否定位到可执行文件，返回不可用原因（仅提前告知）。
pub fn spec_problem(spec: &str, lang: Language) -> Option<String> {
    let spec = spec.trim();
    if spec.is_empty() {
        return None;
    }
    resolve_program(spec, lang).err().map(|err| err.to_string())
}

fn try_editor(spec: &str, path: &Path, lang: Language) -> std::result::Result<(), EditorFailure> {
    // 引号不配对等语法错误不是「未安装」，单独归类以免给出误导提示。
    let tokens = split_command_line(spec, lang).map_err(EditorFailure::InvalidSpec)?;
    if tokens.is_empty() {
        let err = anyhow::anyhow!("{}", lang.program_empty());
        return Err(EditorFailure::InvalidSpec(err));
    }
    let program = resolve_program(spec, lang).map_err(EditorFailure::NotInstalled)?;
    run_editor(&program, path, lang).map_err(EditorFailure::RunFailed)
}

/// 启动编辑器并等待其退出（编辑场景必须阻塞到用户保存完成）。
fn run_editor(program: &Program, path: &Path, lang: Language) -> Result<()> {
    debug_log!(
        "editor::run_editor: 启动 `{}`, args={:?}, path={}",
        program.bin.display(),
        program.args,
        path.display()
    );
    let status = program
        .command()
        .arg(path)
        .status()
        .with_context(|| lang.program_spawn_failed(&program.describe()))?;
    if !status.success() {
        let code = status
            .code()
            .map(|code| code.to_string())
            .unwrap_or_else(|| "signal".to_string());
        bail!("{}", lang.editor_exit_code(&code));
    }
    Ok(())
}

fn env_editor_spec() -> Option<String> {
    ["GG_EDITOR", "VISUAL", "EDITOR"]
        .iter()
        .find_map(|key| env::var(key).ok().filter(|value| !value.trim().is_empty()))
}

fn open_with_system_default(path: &Path, lang: Language) -> Result<()> {
    #[cfg(target_os = "linux")]
    {
        use std::io::IsTerminal;

        // 终端编辑器需要真正的终端，否则会阻塞在读输入上。
        if !std::io::stdin().is_terminal() {
            return platform::open_path(path, OpenTarget::Editor, lang)
                .map_err(|err| err.context(lang.terminal_editor_needs_terminal()));
        }
        for editor in ["nvim", "vim", "vi", "hx", "helix", "nano"] {
            match try_editor(editor, path, lang) {
                Ok(()) => {
                    debug_log!("editor::open_with_system_default: 已用 `{editor}` 打开");
                    return Ok(());
                }
                Err(EditorFailure::NotInstalled(err)) => {
                    debug_log!("editor::open_with_system_default: 未找到 `{editor}`: {err:#}");
                }
                Err(EditorFailure::InvalidSpec(err) | EditorFailure::RunFailed(err)) => {
                    return Err(err).context(lang.editor_launch_failed(editor));
                }
            }
        }
    }
    platform::open_path(path, OpenTarget::Editor, lang).with_context(|| lang.no_editor_found())
}
