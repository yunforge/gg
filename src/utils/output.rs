//! 标准输出写入：吸收 EPIPE，管道提前关闭视为正常结束。

use crate::i18n::Language;
use anyhow::{Context, Result};
use std::io::{self, Write};

pub fn is_broken_pipe(err: &io::Error) -> bool {
    err.kind() == io::ErrorKind::BrokenPipe
}

fn check(result: io::Result<()>, lang: Language) -> Result<()> {
    match result {
        Ok(()) => Ok(()),
        Err(err) if is_broken_pipe(&err) => Ok(()),
        Err(err) => Err(err).context(lang.stdout_write_failed()),
    }
}

/// 逐行写入输出流；下游提前关闭管道时视为正常结束。
pub fn write_lines<W, I>(mut out: W, lines: I, lang: Language) -> Result<()>
where
    W: Write,
    I: IntoIterator<Item = String>,
{
    for line in lines {
        check(writeln!(out, "{line}"), lang)?;
    }
    check(out.flush(), lang)
}

/// 原样写入文本；下游提前关闭管道时视为正常结束。
pub fn write_text<W: Write>(mut out: W, text: &str, lang: Language) -> Result<()> {
    check(out.write_all(text.as_bytes()), lang)?;
    check(out.flush(), lang)
}

/// 写一行诊断信息到 stderr。写失败（stderr 关闭或写满）时静默忽略，
/// 避免 `eprintln!` 在输出错误时 panic。
pub fn stderr_line(args: std::fmt::Arguments<'_>) {
    let mut stderr = io::stderr().lock();
    let _ = stderr.write_fmt(args);
    let _ = stderr.write_all(b"\n");
    let _ = stderr.flush();
}
#[cfg(test)]
mod tests {
    use super::*;

    struct Fails;
    impl Write for Fails {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::Error::other("boom"))
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn writes_text_and_reports_io_errors_once() {
        let mut buffer = Vec::new();
        write_lines(
            &mut buffer,
            vec!["a".to_string(), "b".to_string()],
            Language::Zh,
        )
        .expect("写入");
        assert_eq!(String::from_utf8(buffer).expect("utf8"), "a\nb\n");
        let mut buffer = Vec::new();
        write_text(&mut buffer, "# ls\nno trailing newline", Language::Zh).expect("写入");
        assert_eq!(
            String::from_utf8(buffer).expect("utf8"),
            "# ls\nno trailing newline"
        );
        let err = write_text(Fails, "x", Language::En).expect_err("必须上报");
        let message = format!("{err:#}");
        assert!(
            message.contains("boom") && message.matches("Failed to write to stdout").count() == 1,
            "{message}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn closed_pipe_is_not_an_error() {
        use std::os::unix::net::UnixStream;
        let (reader, writer) = UnixStream::pair().expect("socketpair");
        drop(reader);
        let mut writer = writer;
        write_lines(&mut writer, vec!["x".repeat(1024 * 1024)], Language::Zh)
            .expect("EPIPE 应被吸收");
        assert!(write_text(&mut writer, &"y".repeat(1024 * 1024), Language::Zh).is_ok());
    }
}
