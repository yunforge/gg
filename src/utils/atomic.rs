//! 原子替换文件内容：同目录临时文件 + sync + rename，目标只会是旧内容或新内容。

use anyhow::{Context, Result};
use std::io::Write;
use std::path::{Path, PathBuf};

/// 若 `path` 是符号链接，沿链接找到实际要写入的目标，保留链接本身。
fn resolve_write_target(path: &Path) -> PathBuf {
    let mut current = path.to_path_buf();
    for _ in 0..40 {
        match std::fs::symlink_metadata(&current) {
            Ok(meta) if meta.file_type().is_symlink() => {
                let Ok(target) = std::fs::read_link(&current) else {
                    break;
                };
                current = if target.is_absolute() {
                    target
                } else {
                    current
                        .parent()
                        .filter(|dir| !dir.as_os_str().is_empty())
                        .map_or(target.clone(), |dir| dir.join(&target))
                };
            }
            _ => break,
        }
    }
    current
}

/// 原子替换 `path`。`temp_prefix` 建议以点开头；临时文件不带目标扩展名，
/// 这样笔记目录里的崩溃残留不会被 `scan_commands` 当成笔记。
/// 若目标是符号链接，则替换链接指向的实际文件，不破坏链接。
pub fn replace_file(
    path: &Path,
    content: &str,
    temp_prefix: &str,
    describe_failure: &dyn Fn() -> String,
) -> Result<()> {
    let target = resolve_write_target(path);
    let dir = target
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
    file.persist(&target).with_context(describe_failure)?;
    #[cfg(unix)]
    if let Ok(dir_handle) = std::fs::File::open(dir) {
        let _ = dir_handle.sync_all();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_content_atomically() {
        let temp = tempfile::tempdir().expect("tempdir");
        let path = temp.path().join("note.md");
        replace_file(&path, "old", ".gg-note-", &|| "写入失败".to_string()).expect("首次写");
        replace_file(&path, "new", ".gg-note-", &|| "写入失败".to_string()).expect("覆盖");
        assert_eq!(std::fs::read_to_string(&path).expect("读"), "new");
    }

    #[cfg(unix)]
    #[test]
    fn replace_file_follows_symlink_without_breaking_it() {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir().expect("tempdir");
        let target = temp.path().join("real.md");
        let link = temp.path().join("link.md");
        std::fs::write(&target, "old").expect("写目标");
        symlink("real.md", &link).expect("建链接");
        replace_file(&link, "new", ".gg-note-", &|| "写入失败".to_string()).expect("写链接");
        assert!(
            std::fs::symlink_metadata(&link)
                .expect("stat")
                .file_type()
                .is_symlink()
        );
        assert_eq!(std::fs::read_to_string(&target).expect("读目标"), "new");
        assert_eq!(std::fs::read_to_string(&link).expect("读链接"), "new");
    }
}
