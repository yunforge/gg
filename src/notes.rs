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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NameProblem {
    Empty,
    Whitespace,
    ControlChars,
    PathChars,
    Reserved,
}

fn name_problem(command: &str) -> Option<NameProblem> {
    if command.is_empty() {
        return Some(NameProblem::Empty);
    }
    if command.chars().any(char::is_whitespace) {
        return Some(NameProblem::Whitespace);
    }
    if command.chars().any(char::is_control) {
        return Some(NameProblem::ControlChars);
    }
    if command.chars().any(|c| INVALID_NAME_CHARS.contains(&c)) {
        return Some(NameProblem::PathChars);
    }
    let stem = command.split('.').next().unwrap_or(command);
    if RESERVED_DEVICE_NAMES
        .iter()
        .any(|name| stem.eq_ignore_ascii_case(name))
    {
        return Some(NameProblem::Reserved);
    }
    None
}

/// 校验命令名；失败属于用法错误（退出码 2）。
pub fn validate_command_name(command: &str, lang: Language) -> Result<()> {
    match name_problem(command) {
        None => Ok(()),
        Some(NameProblem::Empty) => Err(error::usage(lang.note_command_empty())),
        Some(NameProblem::Whitespace) => Err(error::usage(lang.note_command_has_whitespace())),
        Some(NameProblem::ControlChars) => Err(error::usage(lang.note_command_has_control_chars())),
        Some(NameProblem::PathChars) => Err(error::usage(lang.note_command_has_path_chars())),
        Some(NameProblem::Reserved) => Err(error::usage(lang.note_command_is_reserved(command))),
    }
}

/// 解析命令名对应的全部已有笔记路径：小写 `.md` 优先，其余大小写变体按路径排序。
/// 这样 `scan_commands` 去重展示的命令名，在删除时可以清理它的全部笔记文件。
pub fn resolve_note_paths(notes_dir: &Path, command: &str) -> Vec<PathBuf> {
    let mut lowercase = None;
    let mut variants = Vec::new();
    if let Ok(entries) = fs::read_dir(notes_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
                continue;
            };
            if stem != command {
                continue;
            }
            let Some(ext) = path.extension().and_then(|ext| ext.to_str()) else {
                continue;
            };
            if !ext.eq_ignore_ascii_case("md") {
                continue;
            }
            if ext == "md" {
                lowercase = Some(path);
            } else {
                variants.push(path);
            }
        }
    }
    if lowercase.is_none() && variants.is_empty() {
        // 目录无法读取时仍尽量直接命中规范文件名。
        let exact = note_path(notes_dir, command);
        if exact.is_file() {
            variants.push(exact);
        }
    }
    variants.sort();
    lowercase.into_iter().chain(variants).collect()
}

/// 解析已有笔记的首选实际路径：优先小写 `.md`，其次接受 `.MD` 等大小写变体。
/// 这样在大小写敏感文件系统上，`gg list` 列出的条目都能被查询与编辑。
pub fn resolve_note_path(notes_dir: &Path, command: &str) -> Option<PathBuf> {
    resolve_note_paths(notes_dir, command).into_iter().next()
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
    // 同名目录不是笔记：按「没有笔记」处理。
    let Some(path) = resolve_note_path(notes_dir, command) else {
        return Ok(None);
    };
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
    if let Some(path) = resolve_note_path(notes_dir, command) {
        return Ok(EnsuredNote {
            path,
            created: false,
        });
    }
    let path = note_path(notes_dir, command);
    let target = path.display().to_string();
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    match options.open(&path) {
        Ok(file) => {
            drop(file);
            if let Err(err) = set_private_permissions(&path) {
                let _ = fs::remove_file(&path);
                return Err(err).with_context(|| lang.note_create_failed(&target));
            }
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

/// 删除已经定位到的笔记文件；返回 `false` 表示文件已不存在。
pub fn remove_note_file(path: &Path, lang: Language) -> Result<bool> {
    if !path.is_file() {
        return Ok(false);
    }
    match fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(err).with_context(|| lang.note_remove_failed(&path.display().to_string())),
    }
}

/// 扫描得到的笔记条目：命令名与其实际文件路径。
struct NoteEntry {
    command: String,
    path: PathBuf,
}

fn is_lowercase_md(path: &Path) -> bool {
    path.extension().and_then(|ext| ext.to_str()) == Some("md")
}

/// 单次目录扫描，列出笔记命令及其文件路径，避免调用方再按命令名逐个解析路径。
fn scan_note_entries(notes_dir: &Path, lang: Language) -> Result<Found<NoteEntry>> {
    if !notes_dir.exists() {
        return Ok(Found::none());
    }
    let mut entries_out = Vec::new();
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
            Ok(file_type) if file_type.is_symlink() => match fs::metadata(&path) {
                Ok(metadata) if metadata.is_file() => {}
                Ok(_) => {
                    skipped.push(Skipped {
                        path,
                        reason: "symlink does not point to a regular file".to_string(),
                    });
                    continue;
                }
                Err(err) => {
                    skipped.push(Skipped {
                        path,
                        reason: format!("broken symlink: {err}"),
                    });
                    continue;
                }
            },
            Ok(_) => continue,
            Err(err) => {
                skipped.push(Skipped {
                    path,
                    reason: err.to_string(),
                });
                continue;
            }
        }
        let Some(ext_os) = path.extension() else {
            continue;
        };
        let Some(ext) = ext_os.to_str() else {
            skipped.push(Skipped {
                path,
                reason: "file extension is not valid UTF-8".to_string(),
            });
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
        if name_problem(stem).is_some() {
            skipped.push(Skipped {
                path,
                reason: "file name is not a valid command name".to_string(),
            });
            continue;
        }
        entries_out.push(NoteEntry {
            command: stem.to_string(),
            path,
        });
    }
    // 同名命令只保留一条，优先小写 `.md`，与 resolve_note_paths 的选择一致。
    entries_out.sort_by(|a, b| {
        a.command
            .cmp(&b.command)
            .then_with(|| is_lowercase_md(&b.path).cmp(&is_lowercase_md(&a.path)))
            .then_with(|| a.path.cmp(&b.path))
    });
    entries_out.dedup_by(|a, b| a.command == b.command);
    Ok(Found {
        items: entries_out,
        skipped,
    })
}

/// 列出笔记命令，同时返回无法读取而被跳过的条目。
pub fn scan_commands(notes_dir: &Path, lang: Language) -> Result<Found<String>> {
    let found = scan_note_entries(notes_dir, lang)?;
    Ok(Found {
        items: found.items.into_iter().map(|entry| entry.command).collect(),
        skipped: found.skipped,
    })
}

pub fn search_commands_by_name(
    notes_dir: &Path,
    keyword: &str,
    lang: Language,
) -> Result<Found<String>> {
    let keyword = keyword.to_lowercase();
    let found = scan_commands(notes_dir, lang)?;
    let items: Vec<String> = found
        .items
        .into_iter()
        .filter(|command| command.to_lowercase().contains(&keyword))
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
    let needle = keyword.to_lowercase();
    if needle.is_empty() {
        return Ok(Found::none());
    }
    let found = scan_note_entries(notes_dir, lang)?;
    let mut skipped = found.skipped;
    let mut items = Vec::new();
    for entry in found.items {
        let content = match fs::read_to_string(&entry.path)
            .with_context(|| lang.note_read_failed(&entry.path.display().to_string()))
        {
            Ok(content) => content,
            Err(err) => {
                skipped.push(Skipped {
                    path: entry.path,
                    reason: format!("{err:#}"),
                });
                continue;
            }
        };
        for (index, line) in content.lines().enumerate() {
            if line.to_lowercase().contains(&needle) {
                items.push(ContentMatch {
                    command: entry.command.clone(),
                    line_number: index + 1,
                    line: line.to_string(),
                });
            }
        }
    }
    Ok(Found { items, skipped })
}

/// 低于该相似度的候选不进入「推荐」，避免把完全无关的命令列出来。
const MIN_SUGGESTION_SCORE: f64 = 0.3;

pub fn suggest_commands(query: &str, commands: &[String], limit: usize) -> Vec<String> {
    let query = query.to_lowercase();
    if query.is_empty() {
        return Vec::new();
    }
    let mut scored: Vec<(f64, &String)> = commands
        .iter()
        .map(|command| {
            let candidate = command.to_lowercase();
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
        .filter(|(score, _)| *score >= MIN_SUGGESTION_SCORE)
        .take(limit)
        .map(|(_, command)| command.clone())
        .collect()
}

fn normalized_similarity(candidate: &str, query: &str) -> f64 {
    let max_len = candidate.chars().count().max(query.chars().count()) as f64;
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
        // written 的路径只在下面的 unix 权限断言里用到；拆开绑定，
        // 否则 Windows/macOS 下报 unused variable（CI 交叉检查 -D warnings）。
        #[cfg(unix)]
        let written = write_note(
            temp.path(),
            "grep",
            "# grep\n\n递归搜索目录\n",
            Language::Zh,
        )
        .expect("写");
        #[cfg(not(unix))]
        write_note(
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
        assert!(suggest_commands("", &commands, 3).is_empty());
        assert!(suggest_commands("zzzzzz", &commands, 3).is_empty());
    }

    #[test]
    fn resolves_uppercase_md_and_skips_invalid_names() {
        let temp = tempfile::tempdir().expect("tempdir");
        fs::write(temp.path().join("foo.MD"), "# foo\n").expect("写大写扩展名");
        assert_eq!(
            read_note(temp.path(), "foo", Language::Zh).expect("读取"),
            Some("# foo\n".to_string())
        );
        let ensured = ensure_note_file(temp.path(), "foo", Language::Zh).expect("已有");
        assert!(!ensured.created);
        assert_eq!(ensured.path, temp.path().join("foo.MD"));
        for path in resolve_note_paths(temp.path(), "foo") {
            assert!(remove_note_file(&path, Language::Zh).expect("删除"));
        }
        assert!(!temp.path().join("foo.MD").exists());

        fs::write(temp.path().join("bad name.md"), "# bad\n").expect("写非法名称");
        let found = scan_commands(temp.path(), Language::Zh).expect("扫描");
        assert!(found.items.is_empty());
        assert_eq!(found.skipped.len(), 1);
        assert_eq!(found.skipped[0].path, temp.path().join("bad name.md"));
    }

    #[test]
    fn removes_all_extension_case_variants_for_same_command() {
        let temp = tempfile::tempdir().expect("tempdir");
        fs::write(temp.path().join("foo.md"), "# lower\n").expect("写小写扩展名");
        fs::write(temp.path().join("foo.MD"), "# upper\n").expect("写大写扩展名");
        let distinct = fs::read_dir(temp.path())
            .expect("读取目录")
            .flatten()
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .eq_ignore_ascii_case("foo.md")
            })
            .count();
        if distinct < 2 {
            // 大小写不敏感文件系统无法同时保存两个变体。
            return;
        }
        let found = scan_commands(temp.path(), Language::Zh).expect("扫描");
        assert_eq!(found.items, vec!["foo".to_string()]);
        assert_eq!(
            read_note(temp.path(), "foo", Language::Zh).expect("读取"),
            Some("# lower\n".to_string())
        );
        assert_eq!(
            resolve_note_paths(temp.path(), "foo"),
            vec![temp.path().join("foo.md"), temp.path().join("foo.MD")]
        );
        for path in resolve_note_paths(temp.path(), "foo") {
            assert!(remove_note_file(&path, Language::Zh).expect("删除"));
        }
        assert!(!temp.path().join("foo.md").exists());
        assert!(!temp.path().join("foo.MD").exists());
        assert!(
            scan_commands(temp.path(), Language::Zh)
                .expect("扫描")
                .items
                .is_empty()
        );
    }

    #[test]
    fn search_and_suggestions_handle_unicode_case() {
        let temp = tempfile::tempdir().expect("tempdir");
        write_note(temp.path(), "grep", "# grep\n\nÜber alles\n", Language::Zh).expect("写");
        let hits: Vec<String> = search_notes_by_content(temp.path(), "über", Language::Zh)
            .expect("搜索")
            .items
            .iter()
            .map(ContentMatch::render)
            .collect();
        assert_eq!(hits, vec!["grep:3: Über alles"]);
    }
}
