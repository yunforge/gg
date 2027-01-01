//! 交互提示端口。

use crate::i18n::Language;
use anyhow::Result;
use std::io::{self, IsTerminal, Write};

#[derive(Debug, Clone, Copy)]
pub struct ConsolePrompter {
    lang: Language,
}

impl ConsolePrompter {
    pub fn new(lang: Language) -> Self {
        Self { lang }
    }

    pub fn is_interactive(&self) -> bool {
        io::stdin().is_terminal()
    }

    pub fn confirm(&self, question: &str, default_yes: bool) -> Result<bool> {
        let mut stderr = io::stderr();
        let default_hint = if default_yes { "Y/n" } else { "y/N" };
        loop {
            write!(stderr, "{question} [{default_hint}]: ")?;
            stderr.flush()?;
            let mut input = String::new();
            if io::stdin().read_line(&mut input)? == 0 {
                // Ctrl-D / EOF 视为否定，不能把默认「是」当作确认。
                return Ok(false);
            }
            match input.trim().to_ascii_lowercase().as_str() {
                "" => return Ok(default_yes),
                "y" | "yes" => return Ok(true),
                "n" | "no" => return Ok(false),
                _ => writeln!(stderr, "{}", self.lang.yes_no_retry())?,
            }
        }
    }

    /// 从候选里选一个，返回选中的候选项原文。
    pub fn choose(&self, prompt: &str, options: &[&str], retry_message: &str) -> Result<String> {
        let mut stderr = io::stderr();
        loop {
            write!(stderr, "{prompt}")?;
            stderr.flush()?;
            let mut input = String::new();
            let read = io::stdin().read_line(&mut input)?;
            let answer = input.trim();
            if read == 0 || answer.is_empty() {
                return Ok(options.first().copied().unwrap_or("").to_string());
            }
            if let Ok(number) = answer.parse::<usize>()
                && (1..=options.len()).contains(&number)
            {
                return Ok(options[number - 1].to_string());
            }
            if let Some(hit) = options
                .iter()
                .find(|option| answer.eq_ignore_ascii_case(option))
            {
                return Ok((*hit).to_string());
            }
            writeln!(stderr, "{retry_message}")?;
        }
    }
}
