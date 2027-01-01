use crate::error;
use crate::i18n::Language;
use crate::utils::atomic;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::env;
use std::fs;
use std::path::PathBuf;
use std::time::Duration;
use toml_edit::DocumentMut;

/// AI 提供方；非法取值在反序列化阶段报错。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AiProvider {
    None,
    #[default]
    Claude,
    Codex,
    Gemini,
}

impl AiProvider {
    pub fn code(self) -> &'static str {
        match self {
            AiProvider::None => "none",
            AiProvider::Claude => "claude",
            AiProvider::Codex => "codex",
            AiProvider::Gemini => "gemini",
        }
    }

    /// 预设的可执行文件与固定参数；`None` 表示禁用。
    fn preset(self) -> Option<(&'static str, &'static str)> {
        match self {
            AiProvider::None => None,
            AiProvider::Claude => Some(("claude", "-p --output-format text")),
            AiProvider::Codex => Some(("codex", "exec")),
            AiProvider::Gemini => Some(("gemini", "-p")),
        }
    }
}

/// 本次运行实际要执行的 AI 命令。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AiInvocation {
    Disabled,
    /// 命令行模板；提示词追加为最后一个参数，也可用 `{prompt}` 指定位置。
    Command(String),
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct AppConfig {
    pub ask_before_ai: bool,
    pub auto_save_ai: bool,
    pub ask_before_save: bool,
    pub ai_note_language: String,
    pub ai_provider: AiProvider,
    pub ai_command: Option<String>,
    pub ai_timeout_seconds: u64,
    pub editor: Option<String>,
    pub notes_dir: Option<String>,
    pub language: Option<Language>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            ask_before_ai: true,
            auto_save_ai: true,
            ask_before_save: false,
            ai_note_language: "zh-CN".to_string(),
            ai_provider: AiProvider::Claude,
            ai_command: None,
            ai_timeout_seconds: 180,
            editor: None,
            notes_dir: None,
            language: None,
        }
    }
}

impl AppConfig {
    pub fn load(lang: Language) -> Result<Self> {
        let Ok(path) = config_path(lang) else {
            return Ok(Self::default());
        };
        match fs::read_to_string(&path) {
            Ok(raw) => toml::from_str(&raw)
                .with_context(|| lang.config_parse_failed(&path.display().to_string())),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(err) => {
                Err(err).with_context(|| lang.config_read_failed(&path.display().to_string()))
            }
        }
    }

    pub fn save(&self, lang: Language) -> Result<()> {
        let path = config_path(lang)?;
        if let Some(parent) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
            fs::create_dir_all(parent)
                .with_context(|| lang.config_dir_create_failed(&parent.display().to_string()))?;
        }
        let target = path.display().to_string();
        let existing = match fs::read_to_string(&path) {
            Ok(raw) => raw,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(err) => return Err(err).with_context(|| lang.config_read_failed(&target)),
        };
        let current: Self = if existing.trim().is_empty() {
            Self::default()
        } else {
            toml::from_str(&existing).with_context(|| lang.config_parse_failed(&target))?
        };
        let mut doc: DocumentMut = existing
            .parse()
            .with_context(|| lang.config_parse_failed(&target))?;
        apply_diff(&mut doc, &current, self).context(lang.config_serialize_failed())?;
        let raw = doc.to_string();
        atomic::replace_file(&path, &raw, ".config-", &|| {
            lang.config_write_failed(&target)
        })
    }

    pub fn is_first_run(&self) -> bool {
        self.language.is_none()
    }

    pub fn language(&self) -> Language {
        self.language.unwrap_or_default()
    }

    pub fn editor_spec(&self) -> Option<&str> {
        self.editor
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
    }

    /// 优先级：`ai_command` > `GG_AI_BIN`（兼容 `GG_CLAUDE_BIN`）> `ai_provider` 预设。
    pub fn ai_invocation(&self) -> AiInvocation {
        if let Some(custom) = self
            .ai_command
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            return AiInvocation::Command(custom.to_string());
        }
        let Some((bin, preset_args)) = self.ai_provider.preset() else {
            return AiInvocation::Disabled;
        };
        let bin = ["GG_AI_BIN", "GG_CLAUDE_BIN"]
            .iter()
            .find_map(|key| {
                env::var(key)
                    .ok()
                    .map(|value| value.trim().to_string())
                    .filter(|value| !value.is_empty())
            })
            .unwrap_or_else(|| bin.to_string());
        AiInvocation::Command(format!("{bin} {preset_args}"))
    }

    pub fn ai_timeout(&self) -> Option<Duration> {
        (self.ai_timeout_seconds != 0).then(|| Duration::from_secs(self.ai_timeout_seconds))
    }
}

/// 只把与现有配置不同的字段写回 TOML 文档，其余内容（注释、顺序、字面量风格）保持原样。
fn apply_diff(doc: &mut DocumentMut, current: &AppConfig, config: &AppConfig) -> Result<()> {
    if current.ask_before_ai != config.ask_before_ai {
        set_value(doc, "ask_before_ai", config.ask_before_ai);
    }
    if current.auto_save_ai != config.auto_save_ai {
        set_value(doc, "auto_save_ai", config.auto_save_ai);
    }
    if current.ask_before_save != config.ask_before_save {
        set_value(doc, "ask_before_save", config.ask_before_save);
    }
    if current.ai_note_language != config.ai_note_language {
        set_value(doc, "ai_note_language", config.ai_note_language.as_str());
    }
    if current.ai_provider != config.ai_provider {
        set_value(doc, "ai_provider", config.ai_provider.code());
    }
    if current.ai_command != config.ai_command {
        match config.ai_command.as_deref() {
            Some(command) => set_value(doc, "ai_command", command),
            None => {
                doc.remove("ai_command");
            }
        }
    }
    if current.ai_timeout_seconds != config.ai_timeout_seconds {
        let timeout = i64::try_from(config.ai_timeout_seconds)
            .context("ai_timeout_seconds exceeds TOML integer range")?;
        set_value(doc, "ai_timeout_seconds", timeout);
    }
    if current.editor != config.editor {
        match config.editor.as_deref() {
            Some(editor) => set_value(doc, "editor", editor),
            None => {
                doc.remove("editor");
            }
        }
    }
    if current.notes_dir != config.notes_dir {
        match config.notes_dir.as_deref() {
            Some(dir) => set_value(doc, "notes_dir", dir),
            None => {
                doc.remove("notes_dir");
            }
        }
    }
    if current.language != config.language {
        match config.language {
            Some(lang) => set_value(doc, "language", lang.code()),
            None => {
                doc.remove("language");
            }
        }
    }
    Ok(())
}

/// 更新单个键的值；键已存在时保留其装饰（行尾注释、缩进与换行）。
fn set_value(doc: &mut DocumentMut, key: &str, new: impl Into<toml_edit::Value>) {
    let new = new.into();
    if let Some(item) = doc.get_mut(key) {
        let decor = item.as_value().map(|value| value.decor().clone());
        *item = toml_edit::Item::Value(new);
        if let (Some(decor), Some(value)) = (decor, item.as_value_mut()) {
            *value.decor_mut() = decor;
        }
    } else {
        doc[key] = toml_edit::Item::Value(new);
    }
}

/// 在 clap 解析之前探测界面语言：命令行 `--lang` > 配置里的 `language` > 中文。
pub fn peek_language() -> Language {
    if let Some(lang) = language_from_args(env::args_os().skip(1)) {
        return lang;
    }
    #[derive(Deserialize)]
    struct Peek {
        language: Option<Language>,
    }
    config_path(Language::default())
        .ok()
        .and_then(|path| fs::read_to_string(path).ok())
        .and_then(|raw| toml::from_str::<Peek>(&raw).ok())
        .and_then(|peek| peek.language)
        .unwrap_or_default()
}

/// 从命令行参数里找 `--lang <值>` / `--lang=<值>`；非 UTF-8 参数直接跳过。
fn language_from_args(
    args: impl IntoIterator<Item = impl AsRef<std::ffi::OsStr>>,
) -> Option<Language> {
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let Some(arg) = arg.as_ref().to_str() else {
            continue;
        };
        if let Some(value) = arg.strip_prefix("--lang=")
            && let Some(lang) = Language::parse(value)
        {
            return Some(lang);
        } else if arg == "--lang"
            && let Some(value) = args
                .next()
                .and_then(|value| value.as_ref().to_str().map(str::to_string))
            && let Some(lang) = Language::parse(&value)
        {
            return Some(lang);
        }
    }
    None
}

/// gg 的应用目录：`config.toml`、`notes/` 与 `AGENTS.md` 都在这里。
fn app_dir(lang: Language) -> Result<PathBuf> {
    Ok(system_config_dir()
        .context(lang.config_dir_unknown())?
        .join("gg"))
}

pub fn config_path(lang: Language) -> Result<PathBuf> {
    Ok(app_dir(lang)?.join("config.toml"))
}

pub fn default_notes_dir(lang: Language) -> Result<PathBuf> {
    Ok(app_dir(lang)?.join("notes"))
}

pub fn prompt_path(lang: Language) -> Result<PathBuf> {
    Ok(app_dir(lang)?.join("AGENTS.md"))
}

fn non_blank(value: &std::ffi::OsStr) -> bool {
    !value.is_empty() && value.to_str().is_none_or(|text| !text.trim().is_empty())
}

pub fn resolve_notes_dir(
    cli_override: Option<PathBuf>,
    configured: Option<&str>,
    lang: Language,
) -> Result<PathBuf> {
    if let Some(path) = cli_override {
        if !non_blank(path.as_os_str()) {
            return Err(error::usage(lang.notes_dir_empty()));
        }
        return Ok(path);
    }
    if let Some(path) = env::var_os("GG_NOTES_DIR").filter(|value| non_blank(value)) {
        return Ok(PathBuf::from(path));
    }
    if let Some(raw) = configured.map(str::trim).filter(|value| !value.is_empty()) {
        let path = PathBuf::from(raw);
        if path.is_absolute() {
            return Ok(path);
        }
        // 配置里的相对路径相对配置文件所在目录，便于整个目录随配置目录一起迁移。
        return Ok(app_dir(lang)?.join(path));
    }
    default_notes_dir(lang)
}

/// 系统配置根目录：`GG_CONFIG_DIR` > `dirs::config_dir()` > 环境变量兜底。
fn system_config_dir() -> Option<PathBuf> {
    let absolute = |value: Option<std::ffi::OsString>| {
        value.map(PathBuf::from).filter(|path| path.is_absolute())
    };
    absolute(env::var_os("GG_CONFIG_DIR").filter(|value| !value.is_empty()))
        .or_else(dirs::config_dir)
        .or_else(|| {
            if cfg!(windows) {
                absolute(env::var_os("APPDATA"))
            } else if cfg!(target_os = "macos") {
                absolute(env::var_os("HOME")).map(|home| home.join("Library/Application Support"))
            } else {
                absolute(env::var_os("XDG_CONFIG_HOME"))
                    .or_else(|| absolute(env::var_os("HOME")).map(|home| home.join(".config")))
            }
        })
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_defaults_overrides_and_rejects_invalid_config() {
        let cfg: AppConfig = toml::from_str("").expect("空 toml");
        assert!(
            cfg.ask_before_ai && cfg.auto_save_ai && !cfg.ask_before_save && cfg.is_first_run()
        );
        assert_eq!(
            (
                cfg.ai_note_language.as_str(),
                cfg.ai_provider,
                cfg.ai_timeout()
            ),
            ("zh-CN", AiProvider::Claude, Some(Duration::from_secs(180)))
        );
        let custom: AppConfig = toml::from_str("ask_before_ai = false\nauto_save_ai = false\nask_before_save = true\nai_note_language = \"en\"\neditor = \"vim\"\nlanguage = \"en\"\nai_timeout_seconds = 0\n").expect("合法配置");
        assert!(!custom.ask_before_ai && !custom.auto_save_ai && custom.ask_before_save);
        assert_eq!(
            (custom.editor_spec(), custom.language(), custom.ai_timeout()),
            (Some("vim"), Language::En, None)
        );
        assert!(
            toml::from_str::<AppConfig>("ask_befor_ai = false")
                .expect_err("拼错键")
                .to_string()
                .contains("ask_befor_ai")
        );
        assert!(
            toml::from_str::<AppConfig>("ai_provider = \"openai\"")
                .expect_err("未知 provider")
                .to_string()
                .contains("openai")
        );
        assert_eq!(
            toml::from_str::<AppConfig>("editor = \"   \"")
                .expect("合法")
                .editor_spec(),
            None
        );
        let raw = toml::to_string_pretty(&custom).expect("序列化");
        assert_eq!(toml::from_str::<AppConfig>(&raw).expect("反序列化"), custom);
    }

    #[test]
    fn ai_invocation_and_language_args() {
        assert_eq!(
            AiProvider::Claude.preset(),
            Some(("claude", "-p --output-format text"))
        );
        assert_eq!(AiProvider::Codex.preset(), Some(("codex", "exec")));
        assert_eq!(AiProvider::Gemini.preset(), Some(("gemini", "-p")));
        assert_eq!(AiProvider::None.preset(), None);
        assert_eq!(
            AppConfig {
                ai_provider: AiProvider::None,
                ..AppConfig::default()
            }
            .ai_invocation(),
            AiInvocation::Disabled
        );
        let custom = AppConfig {
            ai_provider: AiProvider::None,
            ai_command: Some(" llm -m x ".into()),
            ..AppConfig::default()
        };
        assert_eq!(
            custom.ai_invocation(),
            AiInvocation::Command("llm -m x".into())
        );
        let blank = AppConfig {
            ai_command: Some("   ".into()),
            ..AppConfig::default()
        };
        assert!(
            matches!(blank.ai_invocation(), AiInvocation::Command(spec) if spec.ends_with(" -p --output-format text"))
        );
        assert_eq!(
            language_from_args(["--lang=en".to_string()]),
            Some(Language::En)
        );
        assert_eq!(
            language_from_args(["gg".to_string(), "--lang".to_string(), "zh".to_string()]),
            Some(Language::Zh)
        );
        assert_eq!(
            language_from_args(["gg".to_string(), "list".to_string()]),
            None
        );
        assert_eq!(language_from_args(["--lang=jp".to_string()]), None);
    }

    #[test]
    fn apply_diff_preserves_comments_order_and_untouched_keys() {
        let existing = "# 顶部注释\nlanguage = 'zh' # 语言\nauto_save_ai = false\n";
        let current: AppConfig = toml::from_str(existing).expect("现有配置合法");
        let mut doc: DocumentMut = existing.parse().expect("解析文档");
        let updated = AppConfig {
            language: Some(Language::En),
            editor: Some("vim".into()),
            ..current.clone()
        };
        apply_diff(&mut doc, &current, &updated).expect("应用差异");
        let raw = doc.to_string();
        assert_eq!(
            raw,
            "# 顶部注释\nlanguage = \"en\" # 语言\nauto_save_ai = false\neditor = \"vim\"\n"
        );
        assert_eq!(
            toml::from_str::<AppConfig>(&raw).expect("结果合法"),
            updated
        );
    }

    #[test]
    fn apply_diff_removes_cleared_editor() {
        let existing = "# 注释\nlanguage = \"en\"\neditor = \"hx\"\n";
        let current: AppConfig = toml::from_str(existing).expect("现有配置合法");
        let mut doc: DocumentMut = existing.parse().expect("解析文档");
        let updated = AppConfig {
            editor: None,
            ..current.clone()
        };
        apply_diff(&mut doc, &current, &updated).expect("应用差异");
        let raw = doc.to_string();
        assert_eq!(raw, "# 注释\nlanguage = \"en\"\n");
        assert_eq!(
            toml::from_str::<AppConfig>(&raw).expect("结果合法"),
            updated
        );
    }

    #[test]
    fn config_accepts_language_aliases_and_rejects_empty_notes_dir() {
        let cfg: AppConfig = toml::from_str("language = \"zh-cn\"\n").expect("别名应合法");
        assert_eq!(cfg.language(), Language::Zh);
        let err =
            resolve_notes_dir(Some(PathBuf::from("   ")), None, Language::Zh).expect_err("空目录");
        assert!(format!("{err:#}").contains("笔记目录不能为空"));
        let temp = tempfile::tempdir().expect("临时目录");
        assert!(resolve_notes_dir(Some(temp.path().join("notes")), None, Language::Zh).is_ok());
    }

    #[test]
    fn configured_notes_dir_is_used_and_overridden_by_cli() {
        let temp = tempfile::tempdir().expect("临时目录");
        let configured = temp.path().join("gg-configured-notes");
        let cli_override = temp.path().join("gg-cli-notes");
        assert_eq!(
            resolve_notes_dir(None, configured.to_str(), Language::Zh).expect("配置目录"),
            configured
        );
        assert_eq!(
            resolve_notes_dir(
                Some(cli_override.clone()),
                configured.to_str(),
                Language::Zh
            )
            .expect("命令行覆盖"),
            cli_override
        );
        assert_eq!(
            resolve_notes_dir(None, Some("   "), Language::Zh).expect("空白回退默认"),
            default_notes_dir(Language::Zh).expect("默认目录")
        );
    }

    #[test]
    fn apply_diff_writes_and_removes_configured_notes_dir() {
        let mut doc: DocumentMut = "language = \"zh\"\n".parse().expect("解析文档");
        let current: AppConfig = toml::from_str("language = \"zh\"\n").expect("现有配置合法");
        let with_dir = AppConfig {
            notes_dir: Some("notes".into()),
            ..current.clone()
        };
        apply_diff(&mut doc, &current, &with_dir).expect("写入 notes_dir");
        let raw = doc.to_string();
        assert_eq!(raw, "language = \"zh\"\nnotes_dir = \"notes\"\n");
        assert_eq!(
            toml::from_str::<AppConfig>(&raw).expect("结果合法"),
            with_dir
        );

        apply_diff(&mut doc, &with_dir, &current).expect("移除 notes_dir");
        assert_eq!(doc.to_string(), "language = \"zh\"\n");
    }
}
