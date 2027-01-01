//! 命令行用法错误标记与退出码判定。
//!
//! 2 = 命令行本身用错（clap 结构性错误或 gg 自己的参数校验）；1 = 运行时失败。

/// 命令行用法错误的退出码，与 clap 约定一致。
pub const EXIT_USAGE_ERROR: u8 = 2;
const EXIT_RUNTIME_ERROR: u8 = 1;

/// 标记「这是命令行用法错误」，只承载一条已本地化的文案。
#[derive(Debug)]
pub struct UsageError(String);

impl UsageError {
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl std::fmt::Display for UsageError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for UsageError {}

pub fn usage(message: impl Into<String>) -> anyhow::Error {
    anyhow::Error::new(UsageError::new(message))
}

/// 根据错误链判定退出码：校验失败常被 `with_context` 包一层，必须穿透。
pub fn exit_code_for(err: &anyhow::Error) -> u8 {
    if err.chain().any(|cause| cause.is::<UsageError>()) {
        EXIT_USAGE_ERROR
    } else {
        EXIT_RUNTIME_ERROR
    }
}
