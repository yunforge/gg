//! shell 代码块的极简语法着色：拿不准的地方按纯文本输出。

pub fn is_supported(lang: &str) -> bool {
    matches!(
        lang.trim().to_ascii_lowercase().as_str(),
        "bash" | "sh" | "shell" | "zsh" | "ksh" | "console" | "shell-session"
    )
}

/// 把代码块渲染成带 `<span>` 的高亮 HTML（内容已转义）。
pub fn highlight(code: &str, lang: &str) -> String {
    if !is_supported(lang) {
        return escape_html(code);
    }
    let mut html = String::with_capacity(code.len() * 3);
    for (kind, chunk) in merged(code) {
        match kind.class() {
            Some(class) => html.push_str(&format!(
                "<span class=\"{class}\">{}</span>",
                escape_html(&chunk)
            )),
            None => html.push_str(&escape_html(&chunk)),
        }
    }
    html
}

fn merged(code: &str) -> Vec<(TokenKind, String)> {
    let mut out: Vec<(TokenKind, String)> = Vec::new();
    for (kind, text) in tokenize(code) {
        match out.last_mut() {
            Some((last_kind, last_text)) if *last_kind == kind => last_text.push_str(text),
            _ => out.push((kind, text.to_string())),
        }
    }
    out
}

pub fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TokenKind {
    Plain,
    Prompt,
    Comment,
    Str,
    Variable,
    Option,
    Command,
    Keyword,
    Number,
    Operator,
}

impl TokenKind {
    fn class(self) -> Option<&'static str> {
        Some(match self {
            TokenKind::Plain => return None,
            TokenKind::Prompt => "tok-prompt",
            TokenKind::Comment => "tok-comment",
            TokenKind::Str => "tok-str",
            TokenKind::Variable => "tok-var",
            TokenKind::Option => "tok-opt",
            TokenKind::Command => "tok-cmd",
            TokenKind::Keyword => "tok-kw",
            TokenKind::Number => "tok-num",
            TokenKind::Operator => "tok-op",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Quote {
    #[default]
    None,
    Single,
    Double,
}

fn tokenize(code: &str) -> Vec<(TokenKind, &str)> {
    let mut tokens = Vec::new();
    let mut quote = Quote::None;
    for line in code.split_inclusive('\n') {
        scan_line(line, &mut quote, &mut tokens);
    }
    tokens
}

/// 终端渲染用的 token 流；不支持的语言整体按纯文本返回。
pub(crate) fn tokens<'a>(code: &'a str, lang: &str) -> Vec<(TokenKind, &'a str)> {
    if is_supported(lang) {
        tokenize(code)
    } else if code.is_empty() {
        Vec::new()
    } else {
        vec![(TokenKind::Plain, code)]
    }
}

fn scan_line<'a>(line: &'a str, quote: &mut Quote, out: &mut Vec<(TokenKind, &'a str)>) {
    let len = line.len();
    let mut pos = 0usize;
    let mut at_command = true;
    let mut at_line_start = true;
    while pos < len {
        if *quote != Quote::None {
            let terminator = if *quote == Quote::Single { '\'' } else { '"' };
            let (end, closed) = quote_end(line, pos, terminator, *quote);
            let width = terminator.len_utf8();
            if closed {
                push(out, TokenKind::Str, &line[pos..end + width]);
                *quote = Quote::None;
                pos = end + width;
            } else {
                push(out, TokenKind::Str, &line[pos..]);
                pos = len;
            }
            continue;
        }
        let rest = &line[pos..];
        let ch = rest.chars().next().expect("pos 在字符边界内");
        if at_line_start && ch == '$' && rest[1..].starts_with(' ') {
            push(out, TokenKind::Prompt, &line[pos..pos + 1]);
            pos += 1;
            at_line_start = false;
            at_command = true;
            continue;
        }
        at_line_start = false;
        match ch {
            '#' if pos == 0
                || line[..pos]
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_whitespace() || is_operator_char(c)) =>
            {
                push(out, TokenKind::Comment, &line[pos..]);
                pos = len;
            }
            '\'' | '"' => {
                *quote = if ch == '\'' {
                    Quote::Single
                } else {
                    Quote::Double
                };
                push(out, TokenKind::Str, &line[pos..pos + 1]);
                pos += 1;
            }
            '$' if rest.starts_with("$(") => {
                push(out, TokenKind::Operator, &line[pos..pos + 2]);
                pos += 2;
                at_command = true;
            }
            '$' => {
                let width = variable_width(rest);
                let kind = if width == 1 {
                    TokenKind::Plain
                } else {
                    TokenKind::Variable
                };
                push(out, kind, &line[pos..pos + width]);
                pos += width;
            }
            c if c.is_ascii_digit() => {
                let digits = count_while(rest, |c| c.is_ascii_digit());
                if rest[digits..].starts_with(['<', '>']) {
                    let width = digits + count_while(&rest[digits..], is_operator_char).max(1);
                    push(out, TokenKind::Operator, &line[pos..pos + width]);
                    pos += width;
                    at_command = true;
                } else {
                    push(out, TokenKind::Number, &line[pos..pos + digits]);
                    pos += digits;
                }
            }
            c if is_operator_char(c) => {
                let width = count_while(rest, is_operator_char).max(1);
                let op = &rest[..width];
                push(out, TokenKind::Operator, &line[pos..pos + width]);
                at_command = op.chars().any(|c| matches!(c, '|' | '&' | ';' | '('));
                pos += width;
            }
            c if is_word_char(c) => {
                let width = count_while(rest, is_word_char);
                let word = &line[pos..pos + width];
                let kind = if word.chars().all(|ch| ch == '-') {
                    TokenKind::Plain
                } else if is_keyword(word) {
                    TokenKind::Keyword
                } else if is_option(word) {
                    TokenKind::Option
                } else if at_command {
                    TokenKind::Command
                } else {
                    TokenKind::Plain
                };
                push(out, kind, word);
                pos += width;
                at_command = kind == TokenKind::Keyword && matches!(word, "do" | "then" | "else");
            }
            _ => {
                let width = count_while(rest, |c| {
                    !is_word_char(c) && !is_operator_char(c) && !"'\"$#".contains(c)
                })
                .max(1);
                push(out, TokenKind::Plain, &line[pos..pos + width]);
                pos += width;
            }
        }
    }
}

fn push<'a>(out: &mut Vec<(TokenKind, &'a str)>, kind: TokenKind, text: &'a str) {
    if !text.is_empty() {
        out.push((kind, text));
    }
}

fn is_keyword(word: &str) -> bool {
    [
        "if", "then", "else", "elif", "fi", "for", "while", "until", "do", "done", "case", "esac",
        "in", "function", "return", "select",
    ]
    .contains(&word)
}

fn is_option(word: &str) -> bool {
    let rest = word.trim_start_matches('-');
    word.starts_with('-')
        && word.len() > rest.len()
        && rest
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric())
}

fn is_word_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || "_-./~*?=:@%+,".contains(ch)
}

fn is_operator_char(ch: char) -> bool {
    "|&;<>()".contains(ch)
}

fn count_while(rest: &str, predicate: impl Fn(char) -> bool) -> usize {
    rest.char_indices()
        .take_while(|(_, ch)| predicate(*ch))
        .map(|(index, ch)| index + ch.len_utf8())
        .last()
        .unwrap_or(0)
}

fn variable_width(rest: &str) -> usize {
    let mut chars = rest.chars();
    chars.next();
    match chars.next() {
        Some('{') => rest.find('}').map_or(1, |end| end + 1),
        Some(c) if c.is_ascii_alphabetic() || c == '_' => {
            1 + count_while(&rest[1..], |c| c.is_ascii_alphanumeric() || c == '_')
        }
        Some(c) if c.is_ascii_digit() => 1 + count_while(&rest[1..], |c| c.is_ascii_digit()),
        Some('?' | '@' | '*' | '#' | '$' | '!' | '-') => 2,
        _ => 1,
    }
}

fn quote_end(line: &str, from: usize, terminator: char, quote: Quote) -> (usize, bool) {
    let mut escaped = false;
    for (offset, ch) in line[from..].char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if quote == Quote::Double && ch == '\\' {
            escaped = true;
            continue;
        }
        if ch == terminator {
            return (from + offset, true);
        }
    }
    (line.len(), false)
}
#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(code: &str) -> Vec<(Option<&'static str>, String)> {
        merged(code)
            .into_iter()
            .filter(|(_, text)| !text.trim().is_empty())
            .map(|(kind, text)| (kind.class(), text.trim().to_string()))
            .collect()
    }

    fn has(tokens: &[(Option<&'static str>, String)], class: &str, text: &str) -> bool {
        tokens.iter().any(|(c, t)| *c == Some(class) && t == text)
    }

    #[test]
    fn language_support_escaping_and_tokens() {
        for lang in ["bash", "sh", "zsh", "BASH", " shell ", "console"] {
            assert!(is_supported(lang));
        }
        for lang in ["python", "json", "", "go"] {
            assert!(!is_supported(lang));
        }
        assert_eq!(highlight("a < b", "python"), "a &lt; b");
        let html = highlight("echo \"<script>&\"\n", "bash");
        assert!(
            !html.contains("<script>") && html.contains("&lt;script&gt;") && html.contains("&amp;")
        );
        let prompt = kinds("$ grep -rn");
        for (c, t) in [("tok-prompt", "$"), ("tok-cmd", "grep"), ("tok-opt", "-rn")] {
            assert!(has(&prompt, c, t), "{prompt:?}");
        }
        assert_eq!(
            kinds("# 递归搜索\n"),
            vec![(Some("tok-comment"), "# 递归搜索".into())]
        );
        assert!(!has(&kinds("echo a#b\n"), "tok-comment", "a#b"));
        let vars = kinds("echo $HOME ${PWD} $1 $");
        for (c, t) in [
            ("tok-cmd", "echo"),
            ("tok-var", "$HOME"),
            ("tok-var", "${PWD}"),
            ("tok-var", "$1"),
        ] {
            assert!(has(&vars, c, t), "{vars:?}");
        }
        assert!(vars.iter().any(|(c, t)| c.is_none() && t == "$"));
        let keywords = kinds("for f in *.md; do echo \"$f\"; done\n");
        for (c, t) in [
            ("tok-kw", "for"),
            ("tok-kw", "do"),
            ("tok-kw", "done"),
            ("tok-str", "\"$f\""),
        ] {
            assert!(has(&keywords, c, t), "{keywords:?}");
        }
        let ops = kinds("test -f x && echo $HOME || exit 1\n");
        for (c, t) in [
            ("tok-op", "&&"),
            ("tok-op", "||"),
            ("tok-cmd", "echo"),
            ("tok-cmd", "exit"),
            ("tok-num", "1"),
        ] {
            assert!(has(&ops, c, t), "{ops:?}");
        }
        assert!(has(&kinds("cmd 2>> /tmp/log\n"), "tok-op", "2>>"));
        assert!(has(&kinds("$(which git) --version\n"), "tok-cmd", "which"));
    }

    #[test]
    fn tokenizing_is_lossless() {
        for sample in [
            "$ grep -rn \"TODO\" ./src\n",
            "# 注释\n",
            "for f in *.md; do echo \"$f\"; done\n",
            "cmd 2>> log || exit 1\n",
            "$(which git) --version\n",
            "echo \"未闭合\n第二行\n",
            "if [ -f x ]; then echo ok; fi\n",
            "echo a#b $ \" \n",
        ] {
            let joined: String = tokenize(sample).into_iter().map(|(_, text)| text).collect();
            assert_eq!(joined, sample, "分词有损: {sample:?}");
        }
    }
}
