pub mod atomic;
pub mod layout;
pub mod output;
pub mod platform;
pub mod process;
pub mod spinner;
pub mod syntax;

/// 统一调试日志：仅当 `GG_DEBUG` 存在时输出。
macro_rules! debug_log {
    ($($arg:tt)*) => {
        if std::env::var_os("GG_DEBUG").is_some() {
            eprintln!(
                "[DEBUG] {} {}",
                humantime::format_rfc3339_seconds(std::time::SystemTime::now()),
                format!($($arg)*)
            );
        }
    };
}

pub(crate) use debug_log;
