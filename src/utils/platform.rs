//! 统一的「用外部程序打开路径」实现（含 WSL 互操作）。

use crate::i18n::Language;
use crate::utils::debug_log;
use anyhow::{Result, bail};
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenTarget {
    Browser,
    Editor,
}

impl OpenTarget {
    pub fn label(self, lang: Language) -> String {
        match self {
            OpenTarget::Browser => lang.opener_target_browser(),
            OpenTarget::Editor => lang.opener_target_editor(),
        }
    }
}

const POWERSHELL_ABS: &str = "/mnt/c/Windows/System32/WindowsPowerShell/v1.0/powershell.exe";
const PWSH_ABS: &str = "/mnt/c/Program Files/PowerShell/7/pwsh.exe";
const CMD_ABS: &str = "/mnt/c/Windows/System32/cmd.exe";
const EXPLORER_ABS: &str = "/mnt/c/Windows/explorer.exe";

pub fn is_wsl() -> bool {
    std::env::var_os("WSL_DISTRO_NAME").is_some()
        || std::env::var_os("WSL_INTEROP").is_some()
        || std::fs::read_to_string("/proc/version")
            .is_ok_and(|version| version.to_ascii_lowercase().contains("microsoft"))
}

pub fn to_windows_path(path: &Path) -> PathBuf {
    match Command::new("wslpath").arg("-w").arg(path).output() {
        Ok(output) if output.status.success() => {
            let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if text.is_empty() {
                path.to_path_buf()
            } else {
                PathBuf::from(text)
            }
        }
        _ => path.to_path_buf(),
    }
}

/// 使用系统默认程序打开 `path`；所有候选失败时错误包含已尝试列表。
pub fn open_path(path: &Path, target: OpenTarget, lang: Language) -> Result<()> {
    if is_wsl() {
        return open_via_wsl(path, target, lang);
    }
    open_native(path, target, lang)
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
fn spawn_opener(
    command: &mut Command,
    path: &Path,
    target: OpenTarget,
    lang: Language,
) -> Result<()> {
    match command.spawn() {
        Ok(_) => Ok(()),
        Err(err) => Err(anyhow::Error::from(err)
            .context(lang.opener_launch_failed(&target.label(lang), &path.display().to_string()))),
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn status_opener(
    command: &mut Command,
    path: &Path,
    target: OpenTarget,
    lang: Language,
) -> Result<()> {
    match command.status() {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => bail!(
            "{} ({status})",
            lang.opener_launch_failed(&target.label(lang), &path.display().to_string())
        ),
        Err(err) => Err(anyhow::Error::from(err)
            .context(lang.opener_launch_failed(&target.label(lang), &path.display().to_string()))),
    }
}

#[cfg(target_os = "windows")]
fn open_native(path: &Path, target: OpenTarget, lang: Language) -> Result<()> {
    let mut command = match target {
        OpenTarget::Browser => {
            let mut command = Command::new("cmd");
            command.args(["/C", "start", ""]);
            command
        }
        OpenTarget::Editor => Command::new("notepad.exe"),
    };
    command.arg(path);
    match target {
        OpenTarget::Browser => status_opener(&mut command, path, target, lang),
        OpenTarget::Editor => spawn_opener(&mut command, path, target, lang),
    }
}

#[cfg(target_os = "macos")]
fn open_native(path: &Path, target: OpenTarget, lang: Language) -> Result<()> {
    let mut command = Command::new("open");
    if target == OpenTarget::Editor {
        command.arg("-e");
    }
    command.arg(path);
    status_opener(&mut command, path, target, lang)
}

#[cfg(target_os = "linux")]
fn open_native(path: &Path, target: OpenTarget, lang: Language) -> Result<()> {
    // `gio` 需要显式子命令，其余候选直接吃路径。
    // 启动器需要等待退出码判断是否成功；浏览器本体启动后常驻，不能阻塞等待。
    let candidates: &[(&str, &[&str], bool)] = match target {
        OpenTarget::Browser => &[
            ("xdg-open", &[], true),
            ("gio", &["open"], true),
            ("gnome-open", &[], true),
            ("kde-open", &[], true),
            ("firefox", &[], false),
            ("chromium", &[], false),
            ("google-chrome", &[], false),
        ],
        OpenTarget::Editor => &[
            ("xdg-open", &[], true),
            ("gio", &["open"], true),
            ("gnome-open", &[], true),
            ("kde-open", &[], true),
        ],
    };
    let mut tried = Vec::new();
    for (name, extra_args, wait_for_exit) in candidates {
        let Ok(bin) = which::which(name) else {
            tried.push((*name).to_string());
            continue;
        };
        let mut command = Command::new(&bin);
        command.args(*extra_args).arg(path);
        let result = if *wait_for_exit {
            status_opener(&mut command, path, target, lang)
        } else {
            spawn_opener(&mut command, path, target, lang)
        };
        match result {
            Ok(()) => {
                debug_log!(
                    "platform::open_native: 已通过 `{name}` 打开 {}",
                    path.display()
                );
                return Ok(());
            }
            Err(err) => {
                debug_log!("platform::open_native: `{name}` 打开失败: {err:#}");
                tried.push(format!("{name}({err:#})"));
            }
        }
    }
    bail!(
        "{}",
        lang.no_opener_found(&target.label(lang), &tried.join(", "))
    )
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
fn open_native(path: &Path, target: OpenTarget, lang: Language) -> Result<()> {
    bail!(
        "{}",
        lang.no_opener_found(&target.label(lang), &path.display().to_string())
    )
}

struct WslAttempt {
    program: String,
    args: Vec<String>,
    /// explorer.exe 打开成功后也常返回非零退出码，不能以退出码判定失败。
    accept_nonzero_exit: bool,
}

fn is_wsl_attempt_success(status: &std::process::ExitStatus, accept_nonzero_exit: bool) -> bool {
    status.success() || accept_nonzero_exit
}

fn open_via_wsl(path: &Path, target: OpenTarget, lang: Language) -> Result<()> {
    let windows_path = to_windows_path(path).display().to_string();
    let mut tried = Vec::new();
    for attempt in wsl_attempts(&windows_path) {
        let WslAttempt {
            program,
            args,
            accept_nonzero_exit,
        } = attempt;
        let Ok(bin) = which::which(&program) else {
            tried.push(program);
            continue;
        };
        let mut command = Command::new(&bin);
        command.args(&args);
        match command.status() {
            Ok(status) if is_wsl_attempt_success(&status, accept_nonzero_exit) => {
                if !status.success() {
                    debug_log!("platform::open_via_wsl: `{program}` 退出码 {status}，按成功处理");
                }
                debug_log!("platform::open_via_wsl: 已通过 `{program}` 打开 {windows_path}");
                return Ok(());
            }
            Ok(status) => {
                debug_log!("platform::open_via_wsl: `{program}` 退出码 {status}");
                tried.push(format!("{program}({status})"));
            }
            Err(err) => {
                debug_log!("platform::open_via_wsl: `{program}` 启动失败: {err}");
                tried.push(format!("{program}({err})"));
            }
        }
    }
    bail!(
        "{}",
        lang.wsl_opener_failed(&target.label(lang), &tried.join(", "))
    )
}

fn wsl_attempts(windows_path: &str) -> Vec<WslAttempt> {
    let path = windows_path.to_string();
    let ps = || powershell_args(&path);
    let cmd = || cmd_args(&path);
    let attempt = |program: &str, args: Vec<String>| WslAttempt {
        program: program.to_string(),
        args,
        accept_nonzero_exit: false,
    };
    let explorer = |program: &str| WslAttempt {
        program: program.to_string(),
        args: vec![path.clone()],
        accept_nonzero_exit: true,
    };
    vec![
        attempt("wslview", vec![path.clone()]),
        attempt("powershell.exe", ps()),
        attempt("pwsh.exe", ps()),
        attempt("cmd.exe", cmd()),
        explorer("explorer.exe"),
        attempt(POWERSHELL_ABS, ps()),
        attempt(PWSH_ABS, ps()),
        attempt(CMD_ABS, cmd()),
        explorer(EXPLORER_ABS),
    ]
}

fn powershell_args(path: &str) -> Vec<String> {
    ["-NoProfile", "-Command", "Start-Process", path]
        .map(str::to_string)
        .into()
}

fn cmd_args(path: &str) -> Vec<String> {
    ["/C", "start", "", path].map(str::to_string).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::ExitStatus;

    #[cfg(unix)]
    fn exit_status(code: i32) -> ExitStatus {
        use std::os::unix::process::ExitStatusExt;
        ExitStatus::from_raw(code << 8)
    }

    #[cfg(windows)]
    fn exit_status(code: i32) -> ExitStatus {
        use std::os::windows::process::ExitStatusExt;
        ExitStatus::from_raw(code as u32)
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn nonzero_exit_only_accepted_when_flagged() {
        assert!(is_wsl_attempt_success(&exit_status(0), false));
        assert!(!is_wsl_attempt_success(&exit_status(1), false));
        assert!(is_wsl_attempt_success(&exit_status(1), true));
    }

    #[test]
    fn explorer_attempts_accept_nonzero_exit() {
        let attempts = wsl_attempts(r"C:\notes\demo.md");
        for attempt in &attempts {
            let is_explorer = attempt.program == "explorer.exe" || attempt.program == EXPLORER_ABS;
            assert_eq!(
                attempt.accept_nonzero_exit, is_explorer,
                "{}",
                attempt.program
            );
        }
        assert!(attempts.iter().any(|a| a.program == "explorer.exe"));
        assert!(attempts.iter().any(|a| a.program == EXPLORER_ABS));
    }
}
