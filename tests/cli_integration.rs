//! 端到端 CLI 测试。
//!
//! 假工具脚本按平台生成：Windows 必须带 `.cmd` 扩展名，Unix 需要可执行位。

use assert_cmd::Command;
use predicates::prelude::*;
use std::fs;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

const NOOP_EDITOR_UNIX: &str = "#!/bin/sh\nexit 0\n";
const NOOP_EDITOR_WIN: &str = "@echo off\r\nexit /b 0\r\n";

fn command_for(temp: &TempDir) -> Command {
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("gg"));
    let appdata = temp.path().join("appdata");
    let home = temp.path().join("home");
    fs::create_dir_all(&appdata).expect("创建 appdata");
    fs::create_dir_all(&home).expect("创建 home");

    // GG_CONFIG_DIR 优先级高于平台 API，避免 Windows/macOS 的配置目录逃出 tempdir。
    cmd.env("GG_CONFIG_DIR", &appdata)
        .env("APPDATA", &appdata)
        .env("XDG_CONFIG_HOME", &appdata)
        .env("HOME", &home)
        .env("USERPROFILE", &home)
        .env("NO_COLOR", "1")
        .env_remove("GG_NOTES_DIR")
        .env_remove("GG_EDITOR")
        .env_remove("VISUAL")
        .env_remove("EDITOR");
    cmd
}

/// 建好临时目录与笔记目录，并预置 `--notes-dir`。
fn setup() -> (TempDir, PathBuf, Command) {
    let temp = TempDir::new().expect("tempdir");
    let notes_dir = temp.path().join("notes");
    fs::create_dir_all(&notes_dir).expect("创建笔记目录");
    let mut cmd = command_for(&temp);
    cmd.arg("--notes-dir").arg(&notes_dir);
    (temp, notes_dir, cmd)
}

fn write_note(notes_dir: &Path, command: &str, markdown: &str) {
    fs::create_dir_all(notes_dir).expect("创建笔记目录");
    fs::write(notes_dir.join(format!("{command}.md")), markdown).expect("写入笔记");
}

fn write_fake_tool(dir: &Path, name: &str, unix_body: &str, windows_body: &str) -> PathBuf {
    fs::create_dir_all(dir).expect("创建夹具目录");
    let path = dir.join(if cfg!(windows) {
        format!("{name}.cmd")
    } else {
        name.to_string()
    });
    fs::write(
        &path,
        if cfg!(windows) {
            windows_body
        } else {
            unix_body
        },
    )
    .expect("写假工具");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(&path).expect("stat 假工具").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&path, perms).expect("chmod 假工具");
    }
    path
}

fn noop_editor(temp: &TempDir) -> PathBuf {
    write_fake_tool(
        temp.path(),
        "noop-editor",
        NOOP_EDITOR_UNIX,
        NOOP_EDITOR_WIN,
    )
}

fn write_config(temp: &TempDir, body: &str) {
    let config_dir = temp.path().join("appdata").join("gg");
    fs::create_dir_all(&config_dir).expect("创建配置目录");
    fs::write(config_dir.join("config.toml"), body).expect("写入配置");
}

/// 假 claude：`--version` 不写标记，标记存在即代表真的走到了生成路径。
fn create_fake_claude(temp: &TempDir) -> PathBuf {
    write_fake_tool(
        temp.path(),
        "fake-claude",
        "#!/bin/sh\n\
         if [ \"$1\" = \"--version\" ]; then echo 'claude 0.0.1'; exit 0; fi\n\
         if [ -n \"$GG_TEST_HANG\" ]; then sleep 30; exit 0; fi\n\
         if [ -n \"$GG_TEST_MARKER\" ]; then echo called >> \"$GG_TEST_MARKER\"; fi\n\
         echo '# foo cheatsheet'\n\
         echo ''\n\
         echo 'foo: test command.'\n\
         echo ''\n\
         echo '- -x: test option'\n",
        "@echo off\r\n\
         if \"%1\"==\"--version\" (\r\n echo claude 0.0.1\r\n exit /b 0\r\n )\r\n\
         if not \"%GG_TEST_HANG%\"==\"\" (\r\n ping -n 30 127.0.0.1 >nul\r\n exit /b 0\r\n )\r\n\
         if not \"%GG_TEST_MARKER%\"==\"\" echo called >> \"%GG_TEST_MARKER%\"\r\n\
         echo # foo cheatsheet\r\n echo.\r\n echo foo: test command.\r\n echo.\r\n echo - -x: test option\r\n",
    )
}

fn fake_ai_tool(dir: &Path, name: &str, tag: &str) -> (PathBuf, PathBuf) {
    let called = dir.join(format!("{name}-called"));
    let bin = write_fake_tool(
        dir,
        name,
        &format!(
            "#!/bin/sh\n: > {}\necho '{tag}'\necho 'foo: test command.'\n",
            called.display()
        ),
        &format!(
            "@echo off\r\ntype nul > \"{}\"\r\necho {tag}\r\necho foo: test command.\r\n",
            called.display()
        ),
    );
    (bin, called)
}

fn prepend_path(cmd: &mut Command, dir: &Path) {
    let existing = std::env::var_os("PATH").unwrap_or_default();
    let paths = std::iter::once(dir.to_path_buf()).chain(std::env::split_paths(&existing));
    cmd.env("PATH", std::env::join_paths(paths).expect("拼接 PATH"));
}

// ---------------------------------------------------------------- 基础查询

#[test]
fn query_existing_note_outputs_rendered_text() {
    let (_temp, notes_dir, mut cmd) = setup();
    write_note(&notes_dir, "ls", "# ls\n列出目录内容\n");
    cmd.arg("ls");
    cmd.assert().success().stdout("ls\n\n列出目录内容\n");
}

#[test]
fn list_outputs_sorted_command_names() {
    let (_temp, notes_dir, mut cmd) = setup();
    write_note(&notes_dir, "b", "# b\n");
    write_note(&notes_dir, "a", "# a\n");
    fs::write(notes_dir.join("ignore.txt"), "noop").expect("写入非 md 文件");
    cmd.arg("list");
    cmd.assert().success().stdout("a\nb\n");
}

#[test]
fn search_matches_file_names_only() {
    let (_temp, notes_dir, mut cmd) = setup();
    write_note(&notes_dir, "grep", "# grep\n正文包含 ls 关键字\n");
    write_note(&notes_dir, "ls", "# ls\n");
    cmd.args(["search", "gr"]);
    cmd.assert().success().stdout("grep\n");
}

#[test]
fn search_ignores_note_bodies_by_default() {
    let (_temp, notes_dir, mut cmd) = setup();
    write_note(&notes_dir, "grep", "# grep\n正文包含关键字\n");
    cmd.args(["search", "关键字"]);
    cmd.assert()
        .failure()
        .code(3)
        .stdout("")
        .stderr(predicate::str::contains("没有名称匹配 `关键字` 的笔记"))
        .stderr(predicate::str::contains("-c"));
}

#[test]
fn search_content_flag_reports_file_line_and_text() {
    let (_temp, notes_dir, mut cmd) = setup();
    write_note(&notes_dir, "grep", "# grep\n\n递归搜索目录\n递归时要小心\n");
    write_note(&notes_dir, "ls", "# ls\n列出目录\n");
    cmd.args(["search", "-c", "递归"]);
    cmd.assert()
        .success()
        .stdout("grep:3: 递归搜索目录\ngrep:4: 递归时要小心\n");
}

#[test]
fn search_content_flag_accepts_long_form() {
    let (_temp, notes_dir, mut cmd) = setup();
    write_note(&notes_dir, "aws", "AWS CLI 用法\n");
    cmd.args(["search", "--content", "aws"]);
    cmd.assert()
        .success()
        .stdout(predicate::str::contains("aws:1: AWS CLI 用法"));
}

#[test]
fn search_content_preserves_indentation() {
    let (_temp, notes_dir, mut cmd) = setup();
    write_note(
        &notes_dir,
        "grep",
        "# grep\n\n```bash\n    grep -rn \"TODO\" ./src\n```\n",
    );
    cmd.args(["search", "-c", "grep -rn"]);
    cmd.assert()
        .success()
        .stdout("grep:4:     grep -rn \"TODO\" ./src\n");
}

#[test]
fn search_without_matches_exits_3() {
    let cases: &[(&[&str], &str)] = &[
        (&[], "没有名称匹配 `zzzz` 的笔记"),
        (&["-c"], "笔记正文中没有匹配 `zzzz` 的内容"),
    ];
    for (extra, expected) in cases {
        let (_temp, notes_dir, mut cmd) = setup();
        write_note(&notes_dir, "ls", "# ls\n列出目录\n");
        cmd.arg("search").args(*extra).arg("zzzz");
        cmd.assert()
            .failure()
            .code(3)
            .stdout(predicate::str::is_empty())
            .stderr(predicate::str::contains(*expected));
    }
}

#[test]
fn content_search_no_match_does_not_suggest_content_flag() {
    let (_temp, notes_dir, mut cmd) = setup();
    write_note(&notes_dir, "ls", "# ls\n");
    cmd.args(["search", "-c", "zzzz"]);
    cmd.assert()
        .failure()
        .code(3)
        .stderr(predicate::str::contains("-c").not());
}

#[test]
fn search_no_match_reason_is_localized() {
    let (_temp, notes_dir, mut cmd) = setup();
    write_note(&notes_dir, "ls", "# ls\n");
    cmd.args(["--lang", "en", "search", "zzzz"]);
    cmd.assert()
        .failure()
        .code(3)
        .stderr(predicate::str::contains("No note name matches `zzzz`"))
        .stderr(predicate::str::contains("没有").not());
}

#[test]
fn search_with_an_empty_keyword_is_a_usage_error() {
    for keyword in ["", "   "] {
        for extra in [Vec::new(), vec!["-c"]] {
            let (_temp, notes_dir, mut cmd) = setup();
            write_note(&notes_dir, "ls", "# ls\n列出目录\n");
            cmd.arg("search").args(&extra).arg(keyword);
            cmd.assert()
                .failure()
                .code(2)
                .stdout(predicate::str::is_empty())
                .stderr(predicate::str::contains("搜索关键词不能为空"));
        }
    }
}

#[test]
fn empty_search_keyword_error_is_localized() {
    let (_temp, _notes_dir, mut cmd) = setup();
    cmd.args(["--lang", "en", "search", ""]);
    cmd.assert()
        .failure()
        .code(2)
        .stderr(predicate::str::contains("cannot be empty"));
}

#[test]
fn list_on_an_empty_directory_still_exits_0() {
    let (_temp, _notes_dir, mut cmd) = setup();
    cmd.arg("list");
    cmd.assert().success().stdout(predicate::str::is_empty());
}

// ---------------------------------------------------------------- 编辑笔记

#[test]
fn edit_notifies_when_it_creates_an_empty_note() {
    let (temp, notes_dir, mut cmd) = setup();
    let editor = noop_editor(&temp);
    cmd.env("GG_EDITOR", &editor).args(["--edit", "newcmd"]);
    cmd.assert()
        .success()
        .stderr(predicate::str::contains("已新建空笔记"));
    assert!(notes_dir.join("newcmd.md").exists());
}

#[test]
fn edit_does_not_claim_creation_for_an_existing_note() {
    let (temp, notes_dir, mut cmd) = setup();
    write_note(&notes_dir, "ls", "# ls\n");
    let editor = noop_editor(&temp);
    cmd.env("GG_EDITOR", &editor).args(["--edit", "ls"]);
    cmd.assert()
        .success()
        .stderr(predicate::str::contains("已新建空笔记").not());
    assert_eq!(
        fs::read_to_string(notes_dir.join("ls.md")).expect("读取笔记"),
        "# ls\n"
    );
}

#[test]
fn missing_configured_editor_falls_through_to_env_editor() {
    let (temp, notes_dir, mut cmd) = setup();
    write_note(&notes_dir, "ls", "# ls\n");
    let marker = temp.path().join("env-editor-ran");
    let env_editor = write_fake_tool(
        temp.path(),
        "env-editor",
        &format!("#!/bin/sh\necho \"$1\" > {}\n", marker.display()),
        &format!("@echo off\r\necho %1 > \"{}\"\r\n", marker.display()),
    );
    write_config(
        &temp,
        "language = \"zh\"\neditor = \"__gg_no_such_editor__\"\n",
    );
    cmd.env("GG_EDITOR", &env_editor).args(["--edit", "ls"]);
    cmd.assert()
        .success()
        .stderr(predicate::str::contains("__gg_no_such_editor__"));
    let recorded = fs::read_to_string(&marker).expect("GG_EDITOR 指定的编辑器应被调用");
    assert!(recorded.contains("ls.md"), "实际: {recorded}");
}

#[test]
fn malformed_configured_editor_is_reported_as_parse_error_not_missing() {
    let (temp, notes_dir, mut cmd) = setup();
    write_note(&notes_dir, "ls", "# ls\n");
    let marker = temp.path().join("env-editor-ran");
    let env_editor = write_fake_tool(
        temp.path(),
        "env-editor",
        &format!("#!/bin/sh\necho \"$1\" > {}\n", marker.display()),
        &format!("@echo off\r\necho %1 > \"{}\"\r\n", marker.display()),
    );
    write_config(&temp, "language = \"zh\"\neditor = \"\\\"vim\"\n");
    cmd.env("GG_EDITOR", &env_editor).args(["--edit", "ls"]);
    cmd.assert()
        .success()
        .stderr(predicate::str::contains("无法解析"))
        .stderr(predicate::str::contains("引号"))
        .stderr(predicate::str::contains("不存在").not());
    let recorded = fs::read_to_string(&marker).expect("GG_EDITOR 指定的编辑器应被调用");
    assert!(recorded.contains("ls.md"), "实际: {recorded}");
}

#[test]
fn failing_editor_is_reported_instead_of_silently_falling_back() {
    let (temp, notes_dir, mut cmd) = setup();
    write_note(&notes_dir, "ls", "# ls\n");
    let editor = write_fake_tool(
        temp.path(),
        "failing-editor",
        "#!/bin/sh\nexit 3\n",
        "@echo off\r\nexit /b 3\r\n",
    );
    cmd.env("GG_EDITOR", &editor).args(["--edit", "ls"]);
    cmd.assert()
        .failure()
        .stderr(predicate::str::contains("执行失败"))
        .stderr(predicate::str::contains("退出码"));
}

#[cfg(target_os = "linux")]
#[test]
fn edit_does_not_launch_a_terminal_editor_without_a_terminal() {
    let (temp, notes_dir, mut cmd) = setup();
    write_note(&notes_dir, "ls", "# ls\n");
    let bin_dir = temp.path().join("bin");
    let launched = temp.path().join("nvim-was-launched");
    write_fake_tool(
        &bin_dir,
        "nvim",
        &format!("#!/bin/sh\necho launched >> {}\n", launched.display()),
        "@echo off\r\necho launched >> launched.txt\r\n",
    );
    cmd.env("PATH", &bin_dir);
    cmd.timeout(std::time::Duration::from_secs(15));
    cmd.args(["--edit", "ls"]);
    let output = cmd.output().expect("运行 gg");
    assert_eq!(output.status.code(), Some(1), "不应因超时被杀掉");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("非交互终端"), "{stderr}");
    assert!(!launched.exists(), "非交互终端下仍然启动了终端编辑器");
}

#[test]
fn yes_flag_authorizes_non_interactive_generation() {
    let (temp, notes_dir, mut cmd) = setup();
    write_config(
        &temp,
        "language = \"zh\"\nask_before_ai = true\nauto_save_ai = true\nask_before_save = true\n",
    );
    let fake_claude = create_fake_claude(&temp);
    let marker = temp.path().join("claude-was-called");
    cmd.env("GG_CLAUDE_BIN", fake_claude)
        .env("GG_TEST_MARKER", &marker)
        .args(["--yes", "foo"]);
    cmd.assert()
        .success()
        .stdout(predicate::str::is_empty())
        .stderr(predicate::str::contains("已保存笔记"))
        .stderr(predicate::str::contains("用 `gg foo` 查看"));
    assert!(marker.exists(), "--yes 应当授权调用 claude");
    assert!(notes_dir.join("foo.md").exists());
}

#[test]
fn yes_flag_is_documented_in_help() {
    for (lang, flag, keyword) in [
        ("zh", "-y, --yes", "对所有询问自动回答"),
        ("en", "-y, --yes", "Answer yes to every prompt"),
    ] {
        let temp = TempDir::new().expect("tempdir");
        let mut cmd = command_for(&temp);
        cmd.args(["--lang", lang, "--help"]);
        cmd.assert()
            .success()
            .stdout(predicate::str::contains(flag))
            .stdout(predicate::str::contains(keyword));
    }
}

#[cfg(unix)]
#[test]
fn list_survives_unreadable_entry_and_warns() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let (_temp, notes_dir, mut cmd) = setup();
    write_note(&notes_dir, "ls", "# ls\n");
    if fs::write(notes_dir.join(OsStr::from_bytes(b"\xff\xfe.md")), "# bad\n").is_err() {
        eprintln!("[跳过] 当前文件系统不接受非 UTF-8 文件名");
        return;
    }
    cmd.arg("list");
    cmd.assert()
        .success()
        .stdout("ls\n")
        .stderr(predicate::str::contains("无法读取"));
}

#[test]
fn unsaved_generated_note_is_still_printed() {
    let (temp, notes_dir, mut cmd) = setup();
    write_config(
        &temp,
        "language = \"zh\"\nai_provider = \"claude\"\nask_before_ai = false\nauto_save_ai = false\n",
    );
    let fake_claude = create_fake_claude(&temp);
    cmd.env("GG_CLAUDE_BIN", fake_claude).arg("foo");
    cmd.assert()
        .success()
        .stdout(predicate::str::contains("foo: test command."))
        .stderr(predicate::str::contains("已跳过保存"));
    assert!(!notes_dir.join("foo.md").exists());
}

#[test]
fn non_interactive_save_confirmation_refuses_to_write() {
    let (temp, notes_dir, mut cmd) = setup();
    write_config(
        &temp,
        "language = \"zh\"\nai_provider = \"claude\"\nask_before_ai = false\nauto_save_ai = true\nask_before_save = true\n",
    );
    let fake_claude = create_fake_claude(&temp);
    cmd.env("GG_CLAUDE_BIN", fake_claude).arg("foo");
    cmd.assert()
        .failure()
        .code(3)
        .stdout(predicate::str::contains("foo: test command."))
        .stderr(predicate::str::contains("保存前需要确认"));
    assert!(
        !notes_dir.join("foo.md").exists(),
        "非交互终端下不得静默保存"
    );
}

// ---------------------------------------------------------------- 删除笔记

#[test]
fn rm_with_yes_deletes_the_note() {
    let (_temp, notes_dir, mut cmd) = setup();
    write_note(&notes_dir, "ls", "# ls\n");
    write_note(&notes_dir, "grep", "# grep\n");
    cmd.args(["-y", "rm", "ls"]);
    cmd.assert()
        .success()
        .stderr(predicate::str::contains("已删除笔记"));
    assert!(!notes_dir.join("ls.md").exists());
    assert!(notes_dir.join("grep.md").exists());
}

#[test]
fn rm_without_yes_refuses_in_a_pipe_and_keeps_the_file() {
    let (_temp, notes_dir, mut cmd) = setup();
    write_note(&notes_dir, "ls", "# ls\n");
    cmd.args(["rm", "ls"]);
    cmd.assert()
        .failure()
        .code(3)
        .stderr(predicate::str::contains("非交互终端"));
    assert!(notes_dir.join("ls.md").exists(), "未确认时不得删除");
}

#[test]
fn rm_reports_missing_note_with_exit_code_3() {
    let (_temp, notes_dir, mut cmd) = setup();
    write_note(&notes_dir, "ls", "# ls\n");
    cmd.args(["-y", "rm", "nope"]);
    cmd.assert()
        .failure()
        .code(3)
        .stderr(predicate::str::contains("未找到命令 `nope`"));
}

#[test]
fn rm_without_arguments_is_a_usage_error() {
    let (_temp, _notes_dir, mut cmd) = setup();
    cmd.arg("rm");
    cmd.assert()
        .failure()
        .code(2)
        .stderr(predicate::str::contains("COMMAND"));
}

#[test]
fn rm_rejects_path_traversal() {
    let (_temp, notes_dir, mut cmd) = setup();
    write_note(&notes_dir, "ls", "# ls\n");
    cmd.args(["-y", "rm", "../etc/passwd"]);
    cmd.assert()
        .failure()
        .code(2)
        .stderr(predicate::str::contains("路径字符"));
    assert!(notes_dir.join("ls.md").exists());
}

#[test]
fn rm_help_is_localized() {
    for (lang, expected) in [
        ("zh", "删除指定命令的笔记"),
        ("en", "Delete the notes for the given commands"),
    ] {
        let temp = TempDir::new().expect("tempdir");
        let mut cmd = command_for(&temp);
        cmd.args(["--lang", lang, "rm", "--help"]);
        cmd.assert()
            .success()
            .stdout(predicate::str::contains(expected))
            .stdout(predicate::str::contains("COMMAND"));
    }
}

#[test]
fn show_reaches_a_note_shadowed_by_a_subcommand() {
    let (_temp, notes_dir, mut cmd) = setup();
    write_note(&notes_dir, "rm", "# rm\n删除文件\n");
    cmd.args(["show", "rm"]);
    cmd.assert()
        .success()
        .stdout(predicate::str::contains("删除文件"));
}

#[test]
fn show_supports_the_edit_flag() {
    let (temp, notes_dir, mut cmd) = setup();
    write_note(&notes_dir, "rm", "# rm\n");
    let editor = noop_editor(&temp);
    cmd.env("GG_EDITOR", &editor).args(["--edit", "show", "rm"]);
    cmd.assert()
        .success()
        .stderr(predicate::str::contains("已新建空笔记").not());
}

#[test]
fn rm_hints_at_git_recovery_when_available() {
    let (temp, notes_dir, mut cmd) = setup();
    write_note(&notes_dir, "ls", "# ls\n");
    fs::create_dir_all(temp.path().join(".git")).expect("造一个假 git 仓库");
    cmd.args(["-y", "rm", "ls"]);
    cmd.assert()
        .success()
        .stderr(predicate::str::contains("git"));
}

// ---------------------------------------------------------------- AI 后端选择

#[test]
fn ai_provider_none_disables_fallback() {
    let (temp, _notes_dir, mut cmd) = setup();
    write_config(&temp, "language = \"zh\"\nai_provider = \"none\"\n");
    let (tool, called) = fake_ai_tool(temp.path(), "claude", "TAG-NONE");
    cmd.env("GG_AI_BIN", &tool).arg("foo");
    cmd.assert()
        .failure()
        .code(3)
        .stderr(predicate::str::contains("AI 回退已关闭"));
    assert!(!called.exists(), "ai_provider = none 时不应调用 AI 工具");
}

#[test]
fn malformed_ai_command_reports_the_parse_reason() {
    let (temp, _notes_dir, mut cmd) = setup();
    write_config(
        &temp,
        "language = \"zh\"\nai_provider = \"none\"\nai_command = 'tool \"--prompt={prompt}'\nask_before_ai = false\n",
    );
    cmd.arg("foo");
    cmd.assert()
        .failure()
        .code(3)
        .stderr(predicate::str::contains("引号"))
        .stderr(predicate::str::contains("已跳过 AI 回退"));

    let (temp, _notes_dir, mut cmd) = setup();
    write_config(
        &temp,
        "language = \"zh\"\nai_provider = \"none\"\nai_command = '{prompt} --flag'\nask_before_ai = false\n",
    );
    cmd.arg("foo");
    cmd.assert()
        .failure()
        .code(3)
        .stderr(predicate::str::contains("可执行文件名"));
}

#[test]
fn custom_ai_command_takes_precedence_over_preset() {
    let (temp, _notes_dir, mut cmd) = setup();
    let (tool, called) = fake_ai_tool(temp.path(), "mytool", "TAG-CUSTOM");
    write_config(
        &temp,
        &format!(
            "language = \"zh\"\nai_provider = \"none\"\nai_command = '{} --flag'\nask_before_ai = false\nauto_save_ai = false\n",
            tool.display()
        ),
    );
    cmd.arg("foo");
    cmd.assert()
        .success()
        .stdout(predicate::str::contains("TAG-CUSTOM"));
    assert!(called.exists(), "自定义命令应被调用");
}

#[test]
fn provider_presets_invoke_their_own_binary() {
    for (provider, bin_name) in [
        ("claude", "claude"),
        ("codex", "codex"),
        ("gemini", "gemini"),
    ] {
        let temp = TempDir::new().expect("tempdir");
        let notes_dir = temp.path().join("notes");
        fs::create_dir_all(&notes_dir).expect("创建笔记目录");
        let bin_dir = temp.path().join("bin");
        let tag = format!("TAG-{}", provider.to_uppercase());
        let (tool, called) = fake_ai_tool(&bin_dir, bin_name, &tag);
        write_config(
            &temp,
            &format!(
                "language = \"zh\"\nai_provider = \"{provider}\"\nask_before_ai = false\nauto_save_ai = false\n"
            ),
        );
        let mut cmd = command_for(&temp);
        prepend_path(&mut cmd, &bin_dir);
        cmd.arg("--notes-dir").arg(&notes_dir).arg("foo");
        cmd.assert()
            .success()
            .stdout(predicate::str::contains(&tag));
        assert!(called.exists(), "{provider} 预设应调用 {bin_name}");
        assert!(tool.exists(), "夹具应写在 bin 目录里");
    }
}

#[test]
fn gg_ai_bin_overrides_preset_binary_only() {
    let (temp, _notes_dir, mut cmd) = setup();
    let (tool, called) = fake_ai_tool(temp.path(), "custom-claude", "TAG-CUSTOM-BIN");
    write_config(
        &temp,
        "language = \"zh\"\nai_provider = \"claude\"\nask_before_ai = false\nauto_save_ai = false\n",
    );
    cmd.env("GG_AI_BIN", &tool).arg("foo");
    cmd.assert()
        .success()
        .stdout(predicate::str::contains("TAG-CUSTOM-BIN"));
    assert!(called.exists(), "应调用 GG_AI_BIN 指定的可执行文件");
}

#[test]
fn generation_prints_progress_when_not_a_terminal() {
    let (temp, _notes_dir, mut cmd) = setup();
    let fake_claude = create_fake_claude(&temp);
    cmd.env("GG_CLAUDE_BIN", fake_claude).args(["-y", "foo"]);
    cmd.assert()
        .success()
        .stderr(predicate::str::contains("正在生成 `foo` 的笔记"));
}

// ---------------------------------------------------------------- 列布局

#[test]
fn list_keeps_one_entry_per_line_when_piped() {
    let (_temp, notes_dir, mut cmd) = setup();
    for name in ["alias", "apt", "awk", "bear", "cat", "chmod"] {
        write_note(&notes_dir, name, "# x\n");
    }
    cmd.arg("list");
    cmd.assert()
        .success()
        .stdout("alias\napt\nawk\nbear\ncat\nchmod\n");
}

// ---------------------------------------------------------------- 未命中路径

#[test]
fn missing_note_without_claude_returns_suggestions() {
    let (_temp, notes_dir, mut cmd) = setup();
    write_note(&notes_dir, "ls", "# ls\n");
    cmd.env("GG_CLAUDE_BIN", "__missing_claude_binary__")
        .arg("lz");
    cmd.assert()
        .failure()
        .code(3)
        .stderr(predicate::str::contains("未找到命令 `lz`，推荐:\nls"))
        .stderr(predicate::str::contains("ls"))
        .stderr(predicate::str::contains("已跳过 AI 回退"));
}

#[test]
fn missing_note_in_piped_output_skips_ai_and_writes_nothing() {
    let (temp, notes_dir, mut cmd) = setup();
    let fake_claude = create_fake_claude(&temp);
    let marker = temp.path().join("claude-was-called");
    cmd.env("GG_CLAUDE_BIN", fake_claude)
        .env("GG_TEST_MARKER", &marker)
        .arg("foo");
    cmd.assert()
        .failure()
        .code(3)
        .stderr(predicate::str::contains("非交互终端"));
    assert!(!marker.exists(), "非交互场景不得调用 claude 生成内容");
    assert!(!notes_dir.join("foo.md").exists(), "非交互场景不得写入笔记");
}

// ---------------------------------------------------------------- AI 回退

#[test]
fn ai_opt_out_allows_non_interactive_generation() {
    let (temp, notes_dir, mut cmd) = setup();
    write_config(
        &temp,
        "language = \"zh\"\nask_before_ai = false\nauto_save_ai = true\nask_before_save = false\n",
    );
    let fake_claude = create_fake_claude(&temp);
    let marker = temp.path().join("claude-was-called");
    cmd.env("GG_CLAUDE_BIN", fake_claude)
        .env("GG_TEST_MARKER", &marker)
        .arg("foo");
    cmd.assert()
        .success()
        .stdout(predicate::str::is_empty())
        .stderr(predicate::str::contains("已保存笔记"))
        .stderr(predicate::str::contains("用 `gg foo` 查看"));
    assert!(marker.exists(), "显式选择后应当调用 claude");
    let saved = fs::read_to_string(notes_dir.join("foo.md")).expect("笔记应已保存");
    assert!(saved.contains("foo: test command."), "实际:\n{saved}");
    assert!(
        !saved.contains("# foo cheatsheet"),
        "首行标题应被剥离:\n{saved}"
    );
}

#[test]
fn hanging_claude_is_terminated_by_timeout() {
    let (temp, notes_dir, mut cmd) = setup();
    write_config(
        &temp,
        "language = \"zh\"\nask_before_ai = false\nauto_save_ai = true\nai_timeout_seconds = 1\n",
    );
    let fake_claude = create_fake_claude(&temp);
    cmd.env("GG_CLAUDE_BIN", fake_claude)
        .env("GG_TEST_HANG", "1")
        .arg("foo");
    let started = std::time::Instant::now();
    cmd.assert()
        .failure()
        .stderr(predicate::str::contains("未返回"));
    let elapsed = started.elapsed();
    assert!(
        elapsed < std::time::Duration::from_secs(20),
        "耗时 {elapsed:?}"
    );
    assert!(!notes_dir.join("foo.md").exists(), "生成失败时不应写入笔记");
}

#[cfg(unix)]
#[test]
fn oversized_ai_stdout_is_reported_and_terminates_writer() {
    let (temp, notes_dir, mut cmd) = setup();
    write_config(
        &temp,
        "language = \"zh\"\nask_before_ai = false\nauto_save_ai = true\nai_timeout_seconds = 5\n",
    );
    let tool = write_fake_tool(
        temp.path(),
        "oversized-ai",
        "#!/bin/sh\nhead -c 16777217 /dev/zero\nsleep 30\n",
        "@echo off\r\nexit /b 0\r\n",
    );
    cmd.env("GG_CLAUDE_BIN", &tool).arg("foo");
    let started = std::time::Instant::now();
    cmd.assert()
        .failure()
        .stderr(predicate::str::contains("AI 输出过大"))
        .stderr(predicate::str::contains("AI 调用失败").not());
    let elapsed = started.elapsed();
    assert!(
        elapsed < std::time::Duration::from_secs(4),
        "超限后应立即终止仍在写的进程，不应等到超时: {elapsed:?}"
    );
    assert!(!notes_dir.join("foo.md").exists(), "超限时不应写入笔记");
}

#[cfg(unix)]
#[test]
fn oversized_ai_stderr_is_reported_as_too_large() {
    let (temp, notes_dir, mut cmd) = setup();
    write_config(
        &temp,
        "language = \"zh\"\nask_before_ai = false\nauto_save_ai = true\n",
    );
    let tool = write_fake_tool(
        temp.path(),
        "oversized-stderr-ai",
        "#!/bin/sh\nhead -c 16777217 /dev/zero >&2\nexit 1\n",
        "@echo off\r\nexit /b 1\r\n",
    );
    cmd.env("GG_CLAUDE_BIN", &tool).arg("foo");
    cmd.assert()
        .failure()
        .stderr(predicate::str::contains("AI 输出过大"))
        .stderr(predicate::str::contains("AI 调用失败").not());
    assert!(!notes_dir.join("foo.md").exists(), "超限时不应写入笔记");
}

// ---------------------------------------------------------------- 配置

#[test]
fn lang_option_persists_and_localizes_help() {
    let temp = TempDir::new().expect("tempdir");
    let mut cmd = command_for(&temp);
    cmd.args(["--lang", "en"]);
    cmd.assert()
        .success()
        .stderr(predicate::str::contains("Language configuration saved"));

    let mut cmd = command_for(&temp);
    cmd.assert()
        .success()
        .stdout(predicate::str::contains(
            "Query your own command notes like man",
        ))
        .stdout(predicate::str::contains("Usage:"))
        .stdout(predicate::str::contains("Commands:"));
}

#[test]
fn lang_flag_still_runs_the_requested_subcommand() {
    let (_temp, notes_dir, mut cmd) = setup();
    write_note(&notes_dir, "ls", "# ls\n");
    cmd.args(["--lang", "en", "list"]);
    cmd.assert()
        .success()
        .stdout("ls\n")
        .stderr(predicate::str::contains("Language configuration saved"));
}

#[test]
fn set_editor_flag_still_runs_the_requested_subcommand() {
    let (_temp, notes_dir, mut cmd) = setup();
    write_note(&notes_dir, "ls", "# ls\n");
    cmd.args(["--set-editor", "hx", "list"]);
    cmd.assert()
        .success()
        .stdout("ls\n")
        .stderr(predicate::str::contains("已保存编辑器配置"));
}

#[test]
fn lang_flag_alone_does_not_print_help() {
    let temp = TempDir::new().expect("tempdir");
    let mut cmd = command_for(&temp);
    cmd.args(["--lang", "en"]);
    cmd.assert()
        .success()
        .stdout(predicate::str::is_empty())
        .stderr(predicate::str::contains("Language configuration saved"));
}

#[test]
fn lang_option_from_argv_localizes_help_immediately() {
    let temp = TempDir::new().expect("tempdir");
    let mut cmd = command_for(&temp);
    cmd.args(["--lang", "en", "--help"]);
    cmd.assert()
        .success()
        .stdout(predicate::str::contains(
            "Query your own command notes like man",
        ))
        .stdout(predicate::str::contains("Usage:"));
}

#[test]
fn invalid_lang_option_fails_loudly() {
    let temp = TempDir::new().expect("tempdir");
    let mut cmd = command_for(&temp);
    cmd.args(["--lang", "jp"]);
    cmd.assert()
        .failure()
        .code(2)
        .stderr(predicate::str::contains("jp"));
}

#[test]
fn invalid_command_line_arguments_exit_with_2() {
    let cases: &[(&[&str], &str)] = &[
        (&["--lang", "jp"], "无效的语言选项"),
        (&["foo bar"], "不能含空格"),
        (&["../etc/passwd"], "路径字符"),
        (&["a|b"], "路径字符"),
        (&["nul"], "保留设备名"),
        (&["rm", "foo bar"], "不能含空格"),
        (&["show", "../x"], "路径字符"),
        (&["search", ""], "搜索关键词不能为空"),
    ];
    for (args, expected) in cases {
        let (_temp, notes_dir, mut cmd) = setup();
        write_note(&notes_dir, "ls", "# ls\n");
        cmd.args(*args);
        cmd.assert()
            .failure()
            .code(2)
            .stderr(predicate::str::contains(*expected));
    }
}

#[test]
fn output_flags_are_rejected_for_non_query_actions() {
    let cases: &[(&[&str], &str)] = &[
        (&["--browser", "list"], "`--browser` 只对查询有效"),
        (&["-b", "search", "x"], "`--browser` 只对查询有效"),
        (&["--browser", "rm", "ls"], "`--browser` 只对查询有效"),
        (&["--edit", "list"], "`--edit` 只对查询有效"),
        (&["-e", "search", "x"], "`--edit` 只对查询有效"),
        (&["--edit", "rm", "ls"], "`--edit` 只对查询有效"),
    ];
    for (args, expected) in cases {
        let (_temp, notes_dir, mut cmd) = setup();
        write_note(&notes_dir, "ls", "# ls\n");
        cmd.args(*args);
        cmd.assert()
            .failure()
            .code(2)
            .stderr(predicate::str::contains(*expected))
            .stderr(predicate::str::contains("`gg --"));
    }
}

#[test]
fn output_flag_validation_happens_before_the_action() {
    let (_temp, notes_dir, mut cmd) = setup();
    write_note(&notes_dir, "ls", "# ls\n");
    cmd.args(["--browser", "--yes", "rm", "ls"]);
    cmd.assert().failure().code(2);
    assert!(notes_dir.join("ls.md").exists(), "用法错误时不得删除笔记");
}

#[test]
fn browser_and_edit_together_are_rejected() {
    for args in [vec!["-b", "-e", "ls"], vec!["-e", "-b", "ls"]] {
        let (_temp, notes_dir, mut cmd) = setup();
        write_note(&notes_dir, "ls", "# ls\n");
        cmd.args(&args);
        cmd.assert()
            .failure()
            .code(2)
            .stderr(predicate::str::contains("不能同时使用"));
    }
}

#[test]
fn output_flag_without_an_action_still_prints_help() {
    let (_temp, _notes_dir, mut cmd) = setup();
    cmd.arg("--browser");
    cmd.assert()
        .success()
        .stdout(predicate::str::contains("用法:"));
}

#[test]
fn set_editor_persists_to_config() {
    let temp = TempDir::new().expect("tempdir");
    let editor = write_fake_tool(temp.path(), "ok-editor", NOOP_EDITOR_UNIX, NOOP_EDITOR_WIN);
    let mut cmd = command_for(&temp);
    cmd.args(["--set-editor", editor.to_str().expect("utf8")]);
    cmd.assert()
        .success()
        .stderr(predicate::str::contains("不可用").not());
    let config_dir = temp.path().join("appdata").join("gg");
    let raw = fs::read_to_string(config_dir.join("config.toml")).expect("配置文件应存在");
    assert!(
        raw.contains("editor = ") && raw.contains("ok-editor"),
        "{raw}"
    );
}

#[test]
fn set_editor_warns_but_still_saves_for_an_unresolvable_spec() {
    let temp = TempDir::new().expect("tempdir");
    let mut cmd = command_for(&temp);
    cmd.args(["--set-editor", "__gg_no_such_editor__"]);
    cmd.assert()
        .success()
        .stderr(predicate::str::contains("不可用"))
        .stderr(predicate::str::contains("__gg_no_such_editor__"))
        .stderr(predicate::str::contains("cannot find").not());
    let config_dir = temp.path().join("appdata").join("gg");
    let raw = fs::read_to_string(config_dir.join("config.toml")).expect("配置文件应存在");
    assert!(raw.contains("__gg_no_such_editor__"), "{raw}");
}

#[test]
fn set_editor_accepts_a_blank_value_as_clearing() {
    let temp = TempDir::new().expect("tempdir");
    let mut cmd = command_for(&temp);
    cmd.args(["--set-editor", "ok-editor"]);
    cmd.assert().success();
    let config_path = temp.path().join("appdata").join("gg").join("config.toml");
    assert!(
        fs::read_to_string(&config_path)
            .expect("配置")
            .contains("ok-editor")
    );
    let mut cmd = command_for(&temp);
    cmd.args(["--set-editor", "   "]);
    cmd.assert()
        .success()
        .stderr(predicate::str::contains("不可用").not());
    let raw = fs::read_to_string(&config_path).expect("配置");
    assert!(!raw.contains("ok-editor"), "空白值应清除编辑器配置:\n{raw}");
}

#[test]
fn config_writes_preserve_comments_and_field_order() {
    let temp = TempDir::new().expect("tempdir");
    let config_dir = temp.path().join("appdata").join("gg");
    fs::create_dir_all(&config_dir).expect("创建配置目录");
    let config_path = config_dir.join("config.toml");
    fs::write(
        &config_path,
        "# 手写注释\nlanguage = 'zh' # 语言\nauto_save_ai = false\n",
    )
    .expect("写入配置");

    let mut cmd = command_for(&temp);
    cmd.args(["--lang", "en", "--set-editor", "__gg_no_such_editor__"]);
    cmd.assert().success();

    let raw = fs::read_to_string(&config_path).expect("配置文件应存在");
    assert_eq!(
        raw,
        "# 手写注释\nlanguage = \"en\" # 语言\nauto_save_ai = false\neditor = \"__gg_no_such_editor__\"\n"
    );
    assert!(!raw.contains("ask_before_ai"), "不应重写默认字段:\n{raw}");
}

#[test]
fn lang_and_set_editor_agree_on_the_language() {
    let temp = TempDir::new().expect("tempdir");
    let mut cmd = command_for(&temp);
    cmd.args(["--lang", "en", "--set-editor", "__gg_no_such_editor__"]);
    cmd.assert()
        .success()
        .stderr(predicate::str::contains("Language configuration saved"))
        .stderr(predicate::str::contains("Editor configuration saved"))
        .stderr(predicate::str::contains("is not usable"))
        .stderr(predicate::str::contains("已保存").not());
}

#[test]
fn invalid_config_reports_the_offending_file() {
    let temp = TempDir::new().expect("tempdir");
    let config_dir = temp.path().join("appdata").join("gg");
    fs::create_dir_all(&config_dir).expect("创建配置目录");
    fs::write(config_dir.join("config.toml"), "language = \"jp\"\n").expect("写入非法配置");
    let mut cmd = command_for(&temp);
    cmd.arg("list");
    cmd.assert()
        .failure()
        .code(1)
        .stderr(predicate::str::contains("无法解析配置文件"))
        .stderr(predicate::str::contains("config.toml"));
}

#[test]
fn default_notes_dir_is_created_on_demand_not_on_list() {
    let temp = TempDir::new().expect("tempdir");
    let mut cmd = command_for(&temp);
    cmd.arg("list");
    cmd.assert().success();
    assert!(
        !temp
            .path()
            .join("appdata")
            .join("gg")
            .join("notes")
            .exists()
    );
}

#[test]
fn notes_dir_precedence_prefers_cli_flag_over_env() {
    let temp = TempDir::new().expect("tempdir");
    let cli_dir = temp.path().join("cli-notes");
    let env_dir = temp.path().join("env-notes");
    write_note(&cli_dir, "fromcli", "# fromcli\n");
    write_note(&env_dir, "fromenv", "# fromenv\n");
    let mut cmd = command_for(&temp);
    cmd.env("GG_NOTES_DIR", &env_dir)
        .arg("--notes-dir")
        .arg(&cli_dir)
        .arg("list");
    cmd.assert().success().stdout("fromcli\n");
}

#[test]
fn notes_dir_from_config_is_used_and_relative_to_config_dir() {
    let temp = TempDir::new().expect("tempdir");
    let config_notes = temp.path().join("appdata").join("gg").join("custom-notes");
    write_note(&config_notes, "fromconfig", "# fromconfig\n");
    write_config(&temp, "language = \"zh\"\nnotes_dir = \"custom-notes\"\n");
    let mut cmd = command_for(&temp);
    cmd.current_dir(temp.path()).arg("list");
    cmd.assert().success().stdout("fromconfig\n");
}

#[test]
fn notes_dir_precedence_prefers_env_and_cli_over_config() {
    let temp = TempDir::new().expect("tempdir");
    let config_dir = temp.path().join("config-notes");
    let env_dir = temp.path().join("env-notes");
    let cli_dir = temp.path().join("cli-notes");
    write_note(&config_dir, "fromconfig", "# fromconfig\n");
    write_note(&env_dir, "fromenv", "# fromenv\n");
    write_note(&cli_dir, "fromcli", "# fromcli\n");
    write_config(
        &temp,
        &format!(
            "language = \"zh\"\nnotes_dir = '{}'\n",
            config_dir.display()
        ),
    );

    let mut cmd = command_for(&temp);
    cmd.env("GG_NOTES_DIR", &env_dir).arg("list");
    cmd.assert().success().stdout("fromenv\n");

    let mut cmd = command_for(&temp);
    cmd.env("GG_NOTES_DIR", &env_dir)
        .arg("--notes-dir")
        .arg(&cli_dir)
        .arg("list");
    cmd.assert().success().stdout("fromcli\n");

    let mut cmd = command_for(&temp);
    cmd.arg("list");
    cmd.assert().success().stdout("fromconfig\n");
}

#[test]
fn path_traversal_is_rejected() {
    let (_temp, _notes_dir, mut cmd) = setup();
    cmd.arg("../etc/passwd");
    cmd.assert()
        .failure()
        .code(2)
        .stderr(predicate::str::contains("路径字符"));
}

// ---------------------------------------------------------------- 边界条件回归

#[test]
fn empty_notes_dir_is_rejected_and_empty_env_falls_back_to_default() {
    let temp = TempDir::new().expect("tempdir");
    let mut cmd = command_for(&temp);
    cmd.args(["--notes-dir", "   ", "list"]);
    cmd.assert()
        .failure()
        .code(2)
        .stderr(predicate::str::contains("笔记目录不能为空"));

    let default_notes = temp.path().join("appdata").join("gg").join("notes");
    write_note(&default_notes, "ls", "# ls\n");
    let mut cmd = command_for(&temp);
    cmd.env("GG_NOTES_DIR", "");
    cmd.arg("list");
    cmd.assert().success().stdout("ls\n");
}

#[test]
fn uppercase_md_extension_is_queryable_and_removable() {
    let (_temp, notes_dir, mut cmd) = setup();
    fs::write(notes_dir.join("foo.MD"), "# foo\n").expect("写大写扩展名");
    cmd.arg("foo");
    cmd.assert().success().stdout("foo\n");

    let (_temp, notes_dir, mut cmd) = setup();
    fs::write(notes_dir.join("foo.MD"), "# foo\n").expect("写大写扩展名");
    cmd.args(["-y", "rm", "foo"]);
    cmd.assert()
        .success()
        .stderr(predicate::str::contains("已删除笔记"));
    assert!(!notes_dir.join("foo.MD").exists());
}

#[test]
fn rm_removes_all_extension_case_variants() {
    let (temp, notes_dir, mut cmd) = setup();
    fs::write(notes_dir.join("foo.md"), "# lower\n").expect("写小写扩展名");
    fs::write(notes_dir.join("foo.MD"), "# upper\n").expect("写大写扩展名");
    let distinct = fs::read_dir(&notes_dir)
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
    let output = cmd.args(["-y", "rm", "foo"]).output().expect("运行 gg");
    assert!(output.status.success(), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(stderr.matches("已删除笔记").count(), 2, "{stderr}");
    assert!(!notes_dir.join("foo.md").exists());
    assert!(!notes_dir.join("foo.MD").exists());

    let mut list = command_for(&temp);
    list.arg("--notes-dir").arg(&notes_dir).arg("list");
    list.assert().success().stdout("");
}

#[test]
fn list_skips_invalid_note_names_and_reports_them() {
    let (_temp, notes_dir, mut cmd) = setup();
    write_note(&notes_dir, "ok", "# ok\n");
    fs::write(notes_dir.join("bad name.md"), "# bad\n").expect("写非法名称");
    cmd.arg("list");
    cmd.assert()
        .success()
        .stdout("ok\n")
        .stderr(predicate::str::contains("有 1 个条目无法读取"));
}

#[test]
fn content_search_handles_unicode_case() {
    let (_temp, notes_dir, mut cmd) = setup();
    write_note(&notes_dir, "grep", "# grep\n\nÜber alles\n");
    cmd.args(["search", "-c", "über"]);
    cmd.assert().success().stdout("grep:3: Über alles\n");
}

#[test]
fn rm_deduplicates_targets_and_reports_partial_missing() {
    let (_temp, notes_dir, mut cmd) = setup();
    write_note(&notes_dir, "ls", "# ls\n");
    cmd.args(["-y", "rm", "ls", "ls", "missing"]);
    let output = cmd.output().expect("运行 gg");
    assert!(output.status.success(), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(stderr.matches("已删除笔记").count(), 1, "{stderr}");
    assert!(stderr.contains("未找到命令 `missing`"), "{stderr}");
    assert!(!notes_dir.join("ls.md").exists());
}

#[test]
fn global_options_after_query_command_are_recognized() {
    let (_temp, notes_dir, mut cmd) = setup();
    write_note(&notes_dir, "ls", "# ls\n");
    cmd.args(["ls", "--lang", "en"]);
    cmd.assert()
        .success()
        .stdout("ls\n")
        .stderr(predicate::str::contains("Language configuration saved"));

    let (_temp, notes_dir, mut cmd) = setup();
    write_note(&notes_dir, "ls", "# ls\n");
    cmd.args(["ls", "-y"]);
    cmd.assert().success().stdout("ls\n");
}

#[test]
fn usage_error_does_not_persist_language_or_editor() {
    let temp = TempDir::new().expect("tempdir");
    let mut cmd = command_for(&temp);
    cmd.args(["--lang", "en", "--set-editor", "vim", "../bad"]);
    cmd.assert()
        .failure()
        .code(2)
        .stderr(predicate::str::contains("unsupported path characters"));
    let config_path = temp.path().join("appdata").join("gg").join("config.toml");
    assert!(!config_path.exists(), "用法错误前不应写入配置");
}

// ---------------------------------------------------------------- Windows 批处理 shim

#[cfg(windows)]
mod windows_batch {
    use super::*;

    const ARGV_ECHO_SRC: &str = r#"use std::io::Write;

fn main() {
    let out = std::env::var_os("GG_ARGV_OUT").expect("GG_ARGV_OUT not set");
    let mut file = std::fs::File::create(out).expect("create argv output");
    for arg in std::env::args().skip(1) {
        file.write_all(arg.as_bytes()).expect("write arg");
        file.write_all(b"\0").expect("write separator");
    }
}
"#;

    const PROMPT_TEMPLATE: &str = "含 %s 与 printf '%s' \"引号\" %PATH% & | < > ^ ! ( ) \\\r\n第二行 {{command}} / {{language}}";

    fn compile_argv_echo(dir: &Path) -> PathBuf {
        let source = dir.join("argv-echo.rs");
        let exe = dir.join("argv-echo.exe");
        fs::write(&source, ARGV_ECHO_SRC).expect("写 argv 回显源码");
        let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
        let output = std::process::Command::new(rustc)
            .args(["--edition=2021", "-o"])
            .arg(&exe)
            .arg(&source)
            .output()
            .expect("运行 rustc");
        assert!(
            output.status.success(),
            "编译 argv 回显程序失败: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        exe
    }

    fn read_argv(path: &Path) -> Vec<String> {
        let raw = fs::read(path).expect("读取参数记录");
        raw.split(|byte| *byte == 0)
            .filter(|chunk| !chunk.is_empty())
            .map(|chunk| String::from_utf8(chunk.to_vec()).expect("参数应为 UTF-8"))
            .collect()
    }

    /// 与 npm cmd-shim 一样通过 `%*` 转发参数；目录名带空格，顺带验证脚本路径的引号处理。
    fn write_cmd_shim(root: &Path, argv_echo: &Path) -> PathBuf {
        let dir = root.join("dir with space");
        fs::create_dir_all(&dir).expect("创建 shim 目录");
        let path = dir.join("fake-ai.cmd");
        let body = format!(
            "@echo off\r\n\"{}\" %*\r\nif errorlevel 1 exit /b 9\r\necho shim-note-ok\r\n",
            argv_echo.display()
        );
        fs::write(&path, body).expect("写假 AI shim");
        path
    }

    #[test]
    fn ai_prompt_with_cmd_metacharacters_reaches_a_cmd_shim_intact() {
        let (temp, notes_dir, mut cmd) = setup();
        let argv_echo = compile_argv_echo(temp.path());
        let shim = write_cmd_shim(temp.path(), &argv_echo);
        let config_dir = temp.path().join("appdata").join("gg");
        fs::create_dir_all(&config_dir).expect("创建配置目录");
        fs::write(config_dir.join("AGENTS.md"), PROMPT_TEMPLATE).expect("写提示词模板");

        let expected_prompt =
            "含 %s 与 printf '%s' \"引号\" %PATH% & | < > ^ ! ( ) \\ 第二行 foo / zh-CN";
        let shim_spec = shim.display();
        let argv_file = temp.path().join("argv.bin");

        write_config(
            &temp,
            &format!(
                "language = \"zh\"\nai_provider = \"none\"\nai_command = '\"{shim_spec}\" --fixed'\nask_before_ai = false\nauto_save_ai = false\n"
            ),
        );
        cmd.env("GG_ARGV_OUT", &argv_file).arg("foo");
        cmd.assert()
            .success()
            .stdout(predicate::str::contains("shim-note-ok"));
        assert_eq!(
            read_argv(&argv_file),
            vec!["--fixed".to_string(), expected_prompt.to_string()]
        );

        fs::remove_file(&argv_file).expect("清除上次参数记录");
        write_config(
            &temp,
            &format!(
                "language = \"zh\"\nai_provider = \"none\"\nai_command = '\"{shim_spec}\" --prompt={{prompt}} --tail'\nask_before_ai = false\nauto_save_ai = false\n"
            ),
        );
        let mut cmd = command_for(&temp);
        cmd.arg("--notes-dir")
            .arg(&notes_dir)
            .env("GG_ARGV_OUT", &argv_file)
            .arg("foo");
        cmd.assert()
            .success()
            .stdout(predicate::str::contains("shim-note-ok"));
        assert_eq!(
            read_argv(&argv_file),
            vec![format!("--prompt={expected_prompt}"), "--tail".to_string()]
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn stdout_write_failure_exits_with_runtime_error() {
    use std::process::{Command as StdCommand, Stdio};
    let temp = TempDir::new().expect("tempdir");
    let notes_dir = temp.path().join("notes");
    write_note(&notes_dir, "ls", "# ls\n");
    let appdata = temp.path().join("appdata");
    let home = temp.path().join("home");
    fs::create_dir_all(&appdata).expect("appdata");
    fs::create_dir_all(&home).expect("home");
    let full = fs::OpenOptions::new()
        .write(true)
        .open("/dev/full")
        .expect("/dev/full");
    let output = StdCommand::new(assert_cmd::cargo::cargo_bin!("gg"))
        .env("GG_CONFIG_DIR", &appdata)
        .env("XDG_CONFIG_HOME", &appdata)
        .env("HOME", &home)
        .env("NO_COLOR", "1")
        .env_remove("GG_NOTES_DIR")
        .env_remove("GG_EDITOR")
        .env_remove("VISUAL")
        .env_remove("EDITOR")
        .arg("--notes-dir")
        .arg(&notes_dir)
        .arg("ls")
        .stdout(Stdio::from(full))
        .output()
        .expect("运行 gg");
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("无法写入标准输出"), "{stderr}");
}
