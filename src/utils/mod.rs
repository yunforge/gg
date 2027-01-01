pub mod atomic;
pub mod layout;
pub mod output;
pub mod platform;
pub mod process;
pub mod spinner;
pub mod syntax;

/// `GG_DEBUG` 为真时输出调试日志；`0` / `false` / `off` / 空值视为关闭。
pub(crate) fn debug_enabled() -> bool {
    let Some(value) = std::env::var_os("GG_DEBUG") else {
        return false;
    };
    let value = value.to_string_lossy();
    let value = value.trim().to_ascii_lowercase();
    !(value.is_empty() || matches!(value.as_str(), "0" | "false" | "no" | "off"))
}

/// 统一调试日志：仅当 `GG_DEBUG` 为真时输出。
macro_rules! debug_log {
    ($($arg:tt)*) => {
        if $crate::utils::debug_enabled() {
            $crate::utils::output::stderr_line(format_args!(
                "[DEBUG] {} {}",
                humantime::format_rfc3339_seconds(std::time::SystemTime::now()),
                format!($($arg)*)
            ));
        }
    };
}

/// 写 stderr 的本地化提示；写失败时不 panic。
macro_rules! eprintln_safe {
    ($($arg:tt)*) => {
        $crate::utils::output::stderr_line(format_args!($($arg)*))
    };
}

pub(crate) use debug_log;
pub(crate) use eprintln_safe;
