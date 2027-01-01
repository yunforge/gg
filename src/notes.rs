use crate::error;
use crate::i18n::Language;
use anyhow::{Context, Result};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub fn note_path(notes_dir: &Path, command: &str) -> PathBuf {
    notes_dir.join(format!("{command}.md"))
}

/// Windows 文件名非法字符；所有平台一律拒绝，笔记目录可能同步到 Windows。
const INVALID_NAME_CHARS: &[char] = &['/', '\\', ':', '*', '?', '"', '<', '>', '|'];

/// Windows 保留设备名（大小写不敏感，带扩展名同样保留）。
const RESERVED_DEVICE_NAMES: &[&str] = &[
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
    "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

/// 校验命令名；失败属于用法错误（退出码 2）。
pub fn validate_command_name(command: &str, lang: Language) -> Result<()> {
    if command.is_empty() {
        return Err(error::usage(lang.note_command_empty()));
    }
    if command.chars().any(char::is_whitespace) {
        return Err(error::usage(lang.note_command_has_whitespace()));
    }
    if command.chars().any(|c| INVALID_NAME_CHARS.contains(&c)) {
        return Err(error::usage(lang.note_command_has_path_chars()));
    }
    let stem = command.split('.').next().unwrap_or(command);
    if RESERVED_DEVICE_NAMES
        .iter()
        .any(|name| stem.eq_ignore_ascii_case(name))
    {
        return Err(error::usage(lang.note_command_is_reserved(command)));
    }
    Ok(())
}

/// [`ensure_note_file`] 的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnsuredNote {
    pub path: PathBuf,
    /// 本次是否新建了空文件。
    pub created: bool,
}

/// 扫描时被跳过的条目：单条错误不应让整个列表失败，但必须让用户知道。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
    pub path: PathBuf,
    pub reason: String,
}

/// 一次扫描或搜索的结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found<T> {
    pub items: Vec<T>,
    pub skipped: Vec<Skipped>,
}

impl<T> Found<T> {
    fn none() -> Self {
        Self {
            items: Vec::new(),
            skipped: Vec::new(),
        }
    }
}

/// 正文搜索命中的一行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentMatch {
    pub command: String,
    /// 1 起始的行号。
    pub line_number: usize,
    pub line: String,
}

impl ContentMatch {
    /// grep 风格输出：`<command>:<行号>: <内容>`，`line` 保留原文整行。
    pub fn render(&self) -> String {
        format!("{}:{}: {}", self.command, self.line_number, self.line)
    }
}

pub fn read_note(notes_dir: &Path, command: &str, lang: Language) -> Result<Option<String>> {
    let path = note_path(notes_dir, command);
    // 同名目录不是笔记：按「没有笔记」处理。
    if !path.is_file() {
        return Ok(None);
    }
    fs::read_to_string(&path)
        .map(Some)
        .with_context(|| lang.note_read_failed(&path.display().to_string()))
}

pub fn write_note(
    notes_dir: &Path,
    command: &str,
    content: &str,
    lang: Language,
) -> Result<PathBuf> {
    fs::create_dir_all(notes_dir)
        .with_context(|| lang.notes_dir_create_failed(&notes_dir.display().to_string()))?;
    let path = note_path(notes_dir, command);
    let target = path.display().to_string();
    // 原子写；临时文件名带 `.tmp`，崩溃残留不会被 `scan_commands` 当成笔记。
    crate::utils::atomic::replace_file(&path, content, ".gg-note-", &|| {
        lang.note_write_failed(&target)
    })?;
    Ok(path)
}

/// 确保笔记文件存在，供 `--edit` 打开。
///
/// 用 `create_new`（`O_CREAT | O_EXCL`）：不覆盖已有内容，也不会跟随悬空符号链接。
pub fn ensure_note_file(notes_dir: &Path, command: &str, lang: Language) -> Result<EnsuredNote> {
    fs::create_dir_all(notes_dir)
        .with_context(|| lang.notes_dir_create_failed(&notes_dir.display().to_string()))?;
    let path = note_path(notes_dir, command);
    let target = path.display().to_string();
    match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
    {
        Ok(file) => {
            drop(file);
            set_private_permissions(&path).with_context(|| lang.note_create_failed(&target))?;
            Ok(EnsuredNote {
                path,
                created: true,
            })
        }
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
            if path.is_file() {
                Ok(EnsuredNote {
                    path,
                    created: false,
                })
            } else {
                Err(err).with_context(|| lang.note_create_failed(&target))
            }
        }
        Err(err) => Err(err).with_context(|| lang.note_create_failed(&target)),
    }
}

/// `gg` 新建的文件一律 0600（属主可读写）。
#[cfg(unix)]
fn set_private_permissions(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))
}

#[cfg(not(unix))]
fn set_private_permissions(_path: &Path) -> io::Result<()> {
    Ok(())
}

/// 删除笔记文件；返回 `false` 表示该命令本来就没有笔记。
pub fn remove_note(notes_dir: &Path, command: &str, lang: Language) -> Result<bool> {
    let path = note_path(notes_dir, command);
    if !path.is_file() {
        return Ok(false);
    }
    fs::remove_file(&path).with_context(|| lang.note_remove_failed(&path.display().to_string()))?;
    Ok(true)
}

/// 列出笔记命令，同时返回无法读取而被跳过的条目。
pub fn scan_commands(notes_dir: &Path, lang: Language) -> Result<Found<String>> {
    if !notes_dir.exists() {
        return Ok(Found::none());
    }
    let mut commands = Vec::new();
    let mut skipped = Vec::new();
    let entries = fs::read_dir(notes_dir)
        .with_context(|| lang.notes_dir_read_failed(&notes_dir.display().to_string()))?;
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(err) => {
                skipped.push(Skipped {
                    path: notes_dir.to_path_buf(),
                    reason: err.to_string(),
                });
                continue;
            }
        };
        let path = entry.path();
        match entry.file_type() {
            Ok(file_type) if file_type.is_file() => {}
            Ok(_) => continue,
            Err(err) => {
                skipped.push(Skipped {
                    path,
                    reason: err.to_string(),
                });
                continue;
            }
        }
        let Some(ext) = path.extension().and_then(|ext| ext.to_str()) else {
            continue;
        };
        if !ext.eq_ignore_ascii_case("md") {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
            skipped.push(Skipped {
                path,
                reason: "file name is not valid UTF-8".to_string(),
            });
            continue;
        };
        commands.push(stem.to_string());
    }
    commands.sort();
    Ok(Found {
        items: commands,
        skipped,
    })
}

pub fn search_commands_by_name(
    notes_dir: &Path,
    keyword: &str,
    lang: Language,
) -> Result<Found<String>> {
    let keyword = keyword.to_ascii_lowercase();
    let found = scan_commands(notes_dir, lang)?;
    let items: Vec<String> = found
        .items
        .into_iter()
        .filter(|command| command.to_ascii_lowercase().contains(&keyword))
        .collect();
    Ok(Found {
        items,
        skipped: found.skipped,
    })
}

/// 按正文内容搜索笔记，返回 grep 风格的命中行（保留行首空白）。
pub fn search_notes_by_content(
    notes_dir: &Path,
    keyword: &str,
    lang: Language,
) -> Result<Found<ContentMatch>> {
    let needle = keyword.to_ascii_lowercase();
    if needle.is_empty() {
        return Ok(Found::none());
    }
    let found = scan_commands(notes_dir, lang)?;
    let mut skipped = found.skipped;
    let mut items = Vec::new();
    for command in found.items {
        let content = match read_note(notes_dir, &command, lang) {
            Ok(Some(content)) => content,
            Ok(None) => continue,
            Err(err) => {
                skipped.push(Skipped {
                    path: note_path(notes_dir, &command),
                    reason: format!("{err:#}"),
                });
                continue;
            }
        };
        for (index, line) in content.lines().enumerate() {
            if line.to_ascii_lowercase().contains(&needle) {
                items.push(ContentMatch {
                    command: command.clone(),
                    line_number: index + 1,
                    line: line.to_string(),
                });
            }
        }
    }
    Ok(Found { items, skipped })
}

pub fn suggest_commands(query: &str, commands: &[String], limit: usize) -> Vec<String> {
    let query = query.to_ascii_lowercase();
    let mut scored: Vec<(f64, &String)> = commands
        .iter()
        .map(|command| {
            let candidate = command.to_ascii_lowercase();
            let mut score = if candidate.contains(&query) {
                2.0
            } else {
                normalized_similarity(&candidate, &query)
            };
            if query.starts_with(&candidate) || candidate.starts_with(&query) {
                score += 1.0;
            }
            (score, command)
        })
        .collect();
    scored.sort_by(|(score_a, name_a), (score_b, name_b)| {
        score_b.total_cmp(score_a).then_with(|| name_a.cmp(name_b))
    });
    scored
        .into_iter()
        .filter(|(score, _)| *score > 0.0)
        .take(limit)
        .map(|(_, command)| command.clone())
        .collect()
}

fn normalized_similarity(candidate: &str, query: &str) -> f64 {
    let max_len = candidate.len().max(query.len()) as f64;
    if max_len == 0.0 {
        return 0.0;
    }
    let distance = strsim::levenshtein(candidate, query) as f64;
    (1.0 - (distance / max_len)).max(0.0)
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_names_and_localizes_errors() {
        for ok in ["ls", "git-status", "console", "com10", "nulify"] {
            assert!(validate_command_name(ok, Language::Zh).is_ok(), "{ok}");
        }
        for bad in [
            "",
            "docker run",
            "../ls",
            "C:ls",
            "a?b",
            "a|b",
            "con",
            "CON",
            "nul.md",
            "lpt9",
        ] {
            assert!(validate_command_name(bad, Language::Zh).is_err(), "{bad}");
        }
        let zh = format!(
            "{:#}",
            validate_command_name("docker run", Language::Zh).unwrap_err()
        );
        assert!(zh.contains("不能含空格") && zh.contains("git-log.md"));
        assert!(
            format!(
                "{:#}",
                validate_command_name("../ls", Language::En).unwrap_err()
            )
            .contains("unsupported path characters")
        );
        assert!(
            format!(
                "{:#}",
                validate_command_name("nul", Language::En).unwrap_err()
            )
            .contains("nul")
        );
    }

    #[test]
    fn notes_are_private_and_scan_ignores_temp_files() {
        let temp = tempfile::tempdir().expect("tempdir");
        let first = ensure_note_file(temp.path(), "ls", Language::Zh).expect("新建");
        assert!(first.created);
        fs::write(&first.path, "# ls\n").expect("写");
        let second = ensure_note_file(temp.path(), "ls", Language::Zh).expect("已有");
        assert!(!second.created && fs::read_to_string(&second.path).expect("读") == "# ls\n");
        let written = write_note(
            temp.path(),
            "grep",
            "# grep\n\n递归搜索目录\n",
            Language::Zh,
        )
        .expect("写");
        fs::write(temp.path().join(".gg-note-AbC123.tmp"), "半截").expect("残留");
        fs::write(temp.path().join("ignore.txt"), "递归").expect("非 md");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |path: &Path| fs::metadata(path).expect("stat").permissions().mode() & 0o777;
            assert_eq!((mode(&first.path), mode(&written)), (0o600, 0o600));
        }
        let found = scan_commands(temp.path(), Language::Zh).expect("扫描");
        assert_eq!(found.items, vec!["grep".to_string(), "ls".to_string()]);
        assert!(found.skipped.is_empty());
        let hits: Vec<String> = search_notes_by_content(temp.path(), "递归", Language::Zh)
            .expect("搜索")
            .items
            .iter()
            .map(ContentMatch::render)
            .collect();
        assert_eq!(hits, vec!["grep:3: 递归搜索目录"]);
        let commands = ["ls", "grep", "lsof", "less"].map(str::to_string);
        assert_eq!(
            suggest_commands("lss", &commands, 3),
            vec!["ls", "less", "lsof"]
        );
    }
}
