//! 原子替换文件内容：同目录临时文件 + sync + rename，目标只会是旧内容或新内容。

use anyhow::{Context, Result};
use std::io::Write;
use std::path::Path;

/// 原子替换 `path`。`temp_prefix` 建议以点开头；临时文件不带目标扩展名，
/// 这样笔记目录里的崩溃残留不会被 `scan_commands` 当成笔记。
pub fn replace_file(
    path: &Path,
    content: &str,
    temp_prefix: &str,
    describe_failure: &dyn Fn() -> String,
) -> Result<()> {
    let dir = path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut file = tempfile::Builder::new()
        .prefix(temp_prefix)
        .suffix(".tmp")
        .tempfile_in(dir)
        .with_context(describe_failure)?;
    file.write_all(content.as_bytes())
        .with_context(describe_failure)?;
    file.as_file().sync_all().with_context(describe_failure)?;
    file.persist(path).with_context(describe_failure)?;
    Ok(())
}
