//! 终端 Markdown 渲染：把 pulldown-cmark 事件排成带 ANSI 样式的文本。

use super::{markdown_options, sanitize_url};
use crate::utils::syntax::{self, TokenKind};
use pulldown_cmark::{
    Alignment, CodeBlockKind, Event, HeadingLevel, LinkType, Parser, Tag, TagEnd,
};
use std::iter::Peekable;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

pub(super) fn render(markdown: &str, width: usize, color: bool) -> String {
    let width = width.max(1);
    let mut events = Parser::new_ext(markdown, markdown_options()).peekable();
    let blocks = parse_blocks(&mut events, None);
    let mut lines = Vec::new();
    layout_blocks(&blocks, width, &[], None, &mut lines);
    let start = lines
        .iter()
        .position(|line| !line.is_empty())
        .unwrap_or(lines.len());
    lines.drain(..start);
    while lines.last().is_some_and(|line| line.is_empty()) {
        lines.pop();
    }
    lines_to_string(&lines, color)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Style {
    bold: bool,
    dim: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    fg: Option<Color>,
}

impl Style {
    fn merge(self, other: Style) -> Style {
        Style {
            bold: self.bold || other.bold,
            dim: self.dim || other.dim,
            italic: self.italic || other.italic,
            underline: self.underline || other.underline,
            strike: self.strike || other.strike,
            fg: other.fg.or(self.fg),
        }
    }

    fn ansi_prefix(self) -> String {
        let mut codes: Vec<&'static str> = Vec::new();
        if self.bold {
            codes.push("1");
        }
        if self.dim {
            codes.push("2");
        }
        if self.italic {
            codes.push("3");
        }
        if self.underline {
            codes.push("4");
        }
        if self.strike {
            codes.push("9");
        }
        if let Some(color) = self.fg {
            codes.push(match color {
                Color::Red => "31",
                Color::Green => "32",
                Color::Yellow => "33",
                Color::Blue => "34",
                Color::Magenta => "35",
                Color::Cyan => "36",
            });
        }
        if codes.is_empty() {
            String::new()
        } else {
            format!("\x1b[{}m", codes.join(";"))
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Color {
    Red,
    Green,
    Yellow,
    Blue,
    Magenta,
    Cyan,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Span {
    text: String,
    style: Style,
}

impl Span {
    fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            style: Style::default(),
        }
    }
}

fn push_span(out: &mut Vec<Span>, text: impl Into<String>, style: Style) {
    let text = text.into();
    if text.is_empty() {
        return;
    }
    if let Some(last) = out.last_mut()
        && last.style == style
    {
        last.text.push_str(&text);
    } else {
        out.push(Span { text, style });
    }
}

#[derive(Debug)]
enum Block {
    Heading {
        level: HeadingLevel,
        spans: Vec<Span>,
    },
    Paragraph(Vec<Span>),
    Code {
        lang: String,
        code: String,
    },
    List(Vec<ListItem>),
    Quote(Vec<Block>),
    Table(Table),
    Rule,
    FootnoteDefinition {
        label: String,
        blocks: Vec<Block>,
    },
}

#[derive(Debug)]
struct ListItem {
    marker: String,
    task: Option<bool>,
    blocks: Vec<Block>,
}

#[derive(Debug)]
struct Table {
    alignments: Vec<Alignment>,
    header: Vec<Vec<Span>>,
    rows: Vec<Vec<Vec<Span>>>,
}

fn parse_blocks<'a, I: Iterator<Item = Event<'a>>>(
    events: &mut Peekable<I>,
    stop: Option<TagEnd>,
) -> Vec<Block> {
    let mut blocks = Vec::new();
    while let Some(event) = events.next() {
        if let Event::End(end) = &event {
            if stop == Some(*end) {
                break;
            }
            continue;
        }
        match event {
            Event::Start(Tag::Paragraph) => {
                let spans = parse_inlines(events, TagEnd::Paragraph, Style::default());
                if !spans.is_empty() {
                    blocks.push(Block::Paragraph(spans));
                }
            }
            Event::Start(Tag::Heading { level, .. }) => {
                let spans = parse_inlines(events, TagEnd::Heading(level), Style::default());
                blocks.push(Block::Heading { level, spans });
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                let lang = match kind {
                    CodeBlockKind::Fenced(info) => {
                        info.split_whitespace().next().unwrap_or("").to_string()
                    }
                    CodeBlockKind::Indented => String::new(),
                };
                let mut code = String::new();
                for event in events.by_ref() {
                    match event {
                        Event::Text(text) => code.push_str(&text),
                        Event::End(TagEnd::CodeBlock) => break,
                        _ => {}
                    }
                }
                blocks.push(Block::Code { lang, code });
            }
            Event::Start(Tag::List(start)) => blocks.push(parse_list(events, start)),
            Event::Start(Tag::BlockQuote(kind)) => {
                let inner = parse_blocks(events, Some(TagEnd::BlockQuote(kind)));
                blocks.push(Block::Quote(inner));
            }
            Event::Start(Tag::FootnoteDefinition(label)) => {
                let inner = parse_blocks(events, Some(TagEnd::FootnoteDefinition));
                blocks.push(Block::FootnoteDefinition {
                    label: label.to_string(),
                    blocks: inner,
                });
            }
            Event::Start(Tag::HtmlBlock) => {
                let spans = parse_inlines(events, TagEnd::HtmlBlock, Style::default());
                if !spans.is_empty() {
                    blocks.push(Block::Paragraph(spans));
                }
            }
            Event::Start(Tag::Table(alignments)) => {
                blocks.push(Block::Table(parse_table(events, alignments)));
            }
            Event::Rule => blocks.push(Block::Rule),
            event if is_inline_event(&event) => {
                let mut spans = Vec::new();
                handle_inline(events, event, Style::default(), &mut spans);
                while let Some(next) = events.peek() {
                    if is_block_boundary(next) {
                        break;
                    }
                    let next = events.next().expect("peeked event");
                    handle_inline(events, next, Style::default(), &mut spans);
                }
                if !spans.is_empty() {
                    blocks.push(Block::Paragraph(spans));
                }
            }
            _ => {}
        }
    }
    blocks
}

fn parse_list<'a, I: Iterator<Item = Event<'a>>>(
    events: &mut Peekable<I>,
    start: Option<u64>,
) -> Block {
    let ordered = start.is_some();
    let mut index = start.unwrap_or(1);
    let mut items = Vec::new();
    while let Some(event) = events.next() {
        match event {
            Event::Start(Tag::Item) => {
                let task = match events.peek() {
                    Some(Event::TaskListMarker(_)) => match events.next() {
                        Some(Event::TaskListMarker(checked)) => Some(checked),
                        _ => None,
                    },
                    _ => None,
                };
                let blocks = parse_blocks(events, Some(TagEnd::Item));
                let marker = if ordered {
                    format!("{index}. ")
                } else {
                    "• ".to_string()
                };
                index += 1;
                items.push(ListItem {
                    marker,
                    task,
                    blocks,
                });
            }
            Event::End(TagEnd::List(_)) => break,
            _ => {}
        }
    }
    Block::List(items)
}

fn parse_table<'a, I: Iterator<Item = Event<'a>>>(
    events: &mut Peekable<I>,
    alignments: Vec<Alignment>,
) -> Table {
    let mut header = Vec::new();
    let mut rows = Vec::new();
    while let Some(event) = events.next() {
        match event {
            Event::Start(Tag::TableHead) => header = parse_table_row(events, TagEnd::TableHead),
            Event::Start(Tag::TableRow) => rows.push(parse_table_row(events, TagEnd::TableRow)),
            Event::End(TagEnd::Table) => break,
            _ => {}
        }
    }
    Table {
        alignments,
        header,
        rows,
    }
}

fn parse_table_row<'a, I: Iterator<Item = Event<'a>>>(
    events: &mut Peekable<I>,
    end: TagEnd,
) -> Vec<Vec<Span>> {
    let mut cells = Vec::new();
    while let Some(event) = events.next() {
        match event {
            Event::End(tag) if tag == end => break,
            Event::Start(Tag::TableCell) => {
                cells.push(parse_inlines(events, TagEnd::TableCell, Style::default()));
            }
            _ => {}
        }
    }
    cells
}

fn parse_inlines<'a, I: Iterator<Item = Event<'a>>>(
    events: &mut Peekable<I>,
    end: TagEnd,
    style: Style,
) -> Vec<Span> {
    let mut spans = Vec::new();
    while let Some(event) = events.next() {
        if let Event::End(tag) = &event {
            if *tag == end {
                break;
            }
            continue;
        }
        handle_inline(events, event, style, &mut spans);
    }
    spans
}

fn handle_inline<'a, I: Iterator<Item = Event<'a>>>(
    events: &mut Peekable<I>,
    event: Event<'a>,
    style: Style,
    out: &mut Vec<Span>,
) {
    match event {
        Event::Text(text) => push_span(out, sanitize_text(&text), style),
        Event::Code(text) => push_span(
            out,
            sanitize_text(&text),
            style.merge(Style {
                fg: Some(Color::Yellow),
                ..Style::default()
            }),
        ),
        Event::Html(html) | Event::InlineHtml(html) => push_span(out, sanitize_text(&html), style),
        Event::SoftBreak => push_span(out, " ", style),
        Event::HardBreak => push_span(out, "\n", style),
        Event::FootnoteReference(name) => push_span(out, format!("[^{name}]"), style),
        Event::TaskListMarker(checked) => {
            push_span(out, if checked { "☑ " } else { "☐ " }, style);
        }
        Event::Start(Tag::Emphasis) => {
            let inner = parse_inlines(
                events,
                TagEnd::Emphasis,
                style.merge(Style {
                    italic: true,
                    ..Style::default()
                }),
            );
            out.extend(inner);
        }
        Event::Start(Tag::Strong) => {
            let inner = parse_inlines(
                events,
                TagEnd::Strong,
                style.merge(Style {
                    bold: true,
                    ..Style::default()
                }),
            );
            out.extend(inner);
        }
        Event::Start(Tag::Strikethrough) => {
            let inner = parse_inlines(
                events,
                TagEnd::Strikethrough,
                style.merge(Style {
                    strike: true,
                    ..Style::default()
                }),
            );
            out.extend(inner);
        }
        Event::Start(Tag::Link {
            link_type,
            dest_url,
            ..
        }) => {
            let url = sanitize_text(&sanitize_url(&dest_url));
            let link_style = style.merge(Style {
                underline: true,
                fg: Some(Color::Cyan),
                ..Style::default()
            });
            let inner = parse_inlines(events, TagEnd::Link, link_style);
            let text: String = inner.iter().map(|span| span.text.as_str()).collect();
            out.extend(inner);
            if !url.is_empty()
                && !matches!(link_type, LinkType::Autolink | LinkType::Email)
                && url != text
            {
                push_span(
                    out,
                    format!(" ({url})"),
                    style.merge(Style {
                        dim: true,
                        ..Style::default()
                    }),
                );
            }
        }
        Event::Start(Tag::Image { .. }) => {
            let inner = parse_inlines(events, TagEnd::Image, style);
            let alt: String = inner.iter().map(|span| span.text.as_str()).collect();
            let alt = alt.trim();
            let label = if alt.is_empty() {
                "[image]".to_string()
            } else {
                format!("[image: {alt}]")
            };
            push_span(
                out,
                label,
                style.merge(Style {
                    dim: true,
                    ..Style::default()
                }),
            );
        }
        _ => {}
    }
}

fn is_inline_event(event: &Event<'_>) -> bool {
    matches!(
        event,
        Event::Text(_)
            | Event::Code(_)
            | Event::Html(_)
            | Event::InlineHtml(_)
            | Event::FootnoteReference(_)
            | Event::SoftBreak
            | Event::HardBreak
            | Event::TaskListMarker(_)
            | Event::Start(
                Tag::Emphasis
                    | Tag::Strong
                    | Tag::Strikethrough
                    | Tag::Link { .. }
                    | Tag::Image { .. }
            )
    )
}

fn is_block_boundary(event: &Event<'_>) -> bool {
    matches!(event, Event::End(_) | Event::Rule)
        || matches!(
            event,
            Event::Start(
                Tag::Paragraph
                    | Tag::Heading { .. }
                    | Tag::BlockQuote(_)
                    | Tag::CodeBlock(_)
                    | Tag::HtmlBlock
                    | Tag::List(_)
                    | Tag::Item
                    | Tag::FootnoteDefinition(_)
                    | Tag::Table(_)
                    | Tag::TableHead
                    | Tag::TableRow
                    | Tag::TableCell
            )
        )
}

fn layout_blocks(
    blocks: &[Block],
    width: usize,
    prefix: &[Span],
    first_prefix: Option<&[Span]>,
    out: &mut Vec<Vec<Span>>,
) {
    let mut first = first_prefix;
    for (index, block) in blocks.iter().enumerate() {
        if index > 0 {
            push_blank(out);
        }
        layout_block(block, width, prefix, first.take(), out);
    }
}

fn push_blank(out: &mut Vec<Vec<Span>>) {
    if out.last().is_some_and(|line| !line.is_empty()) {
        out.push(Vec::new());
    }
}

fn layout_block(
    block: &Block,
    width: usize,
    prefix: &[Span],
    first_prefix: Option<&[Span]>,
    out: &mut Vec<Vec<Span>>,
) {
    let first = first_prefix.unwrap_or(prefix);
    match block {
        Block::Paragraph(spans) => layout_flow_spans(spans, width, prefix, first, out),
        Block::Heading { level, spans } => {
            let heading_style = Style {
                bold: true,
                underline: *level == HeadingLevel::H1,
                ..Style::default()
            };
            let styled: Vec<Span> = spans
                .iter()
                .map(|span| Span {
                    text: span.text.clone(),
                    style: span.style.merge(heading_style),
                })
                .collect();
            layout_flow_spans(&styled, width, prefix, first, out);
        }
        Block::Code { lang, code } => layout_code(code, lang, prefix, first, out),
        Block::List(items) => layout_list(items, width, prefix, first_prefix, out),
        Block::Quote(inner) => layout_quote(inner, width, prefix, first_prefix, out),
        Block::Table(table) => layout_table_block(table, width, prefix, first, out),
        Block::Rule => {
            let available = width.saturating_sub(spans_width(first)).max(1);
            let mut line = first.to_vec();
            push_span(
                &mut line,
                "─".repeat(available),
                Style {
                    dim: true,
                    ..Style::default()
                },
            );
            out.push(line);
        }
        Block::FootnoteDefinition { label, blocks } => {
            layout_footnote(label, blocks, width, prefix, first_prefix, out)
        }
    }
}

fn layout_flow_spans(
    spans: &[Span],
    width: usize,
    prefix: &[Span],
    first_prefix: &[Span],
    out: &mut Vec<Vec<Span>>,
) {
    let available = width
        .saturating_sub(spans_width(prefix).max(spans_width(first_prefix)))
        .max(1);
    for (index, line) in wrap_spans(spans, available).into_iter().enumerate() {
        let mut full = if index == 0 {
            first_prefix.to_vec()
        } else {
            prefix.to_vec()
        };
        full.extend(line);
        out.push(full);
    }
}

fn layout_code(
    code: &str,
    lang: &str,
    prefix: &[Span],
    first_prefix: &[Span],
    out: &mut Vec<Vec<Span>>,
) {
    let code = code.strip_suffix('\n').unwrap_or(code);
    let mut code_lines: Vec<Vec<Span>> = vec![Vec::new()];
    for (kind, text) in syntax::tokens(code, lang) {
        let style = token_style(kind);
        for (index, part) in sanitize_text(text).split('\n').enumerate() {
            if index > 0 {
                code_lines.push(Vec::new());
            }
            if let Some(line) = code_lines.last_mut() {
                push_span(line, part, style);
            }
        }
    }
    for (index, line) in code_lines.into_iter().enumerate() {
        let mut full = if index == 0 {
            first_prefix.to_vec()
        } else {
            prefix.to_vec()
        };
        full.extend(line);
        out.push(full);
    }
}

fn token_style(kind: TokenKind) -> Style {
    let mut style = Style::default();
    match kind {
        TokenKind::Plain => {}
        TokenKind::Prompt => style.fg = Some(Color::Cyan),
        TokenKind::Comment => {
            style.fg = Some(Color::Green);
            style.dim = true;
        }
        TokenKind::Str => style.fg = Some(Color::Yellow),
        TokenKind::Variable => style.fg = Some(Color::Magenta),
        TokenKind::Option => style.fg = Some(Color::Cyan),
        TokenKind::Command => {
            style.fg = Some(Color::Blue);
            style.bold = true;
        }
        TokenKind::Keyword => {
            style.fg = Some(Color::Magenta);
            style.bold = true;
        }
        TokenKind::Number => style.fg = Some(Color::Yellow),
        TokenKind::Operator => style.fg = Some(Color::Red),
    }
    style
}

fn layout_list(
    items: &[ListItem],
    width: usize,
    prefix: &[Span],
    first_prefix: Option<&[Span]>,
    out: &mut Vec<Vec<Span>>,
) {
    for (index, item) in items.iter().enumerate() {
        let base_first = if index == 0 {
            first_prefix.unwrap_or(prefix)
        } else {
            prefix
        };
        let (marker, marker_style) = match item.task {
            Some(true) => (
                "☑ ".to_string(),
                Style {
                    bold: true,
                    fg: Some(Color::Green),
                    ..Style::default()
                },
            ),
            Some(false) => (
                "☐ ".to_string(),
                Style {
                    bold: true,
                    fg: Some(Color::Cyan),
                    ..Style::default()
                },
            ),
            None => (
                item.marker.clone(),
                Style {
                    bold: true,
                    fg: Some(Color::Cyan),
                    ..Style::default()
                },
            ),
        };
        let marker_width = marker.width();
        let mut item_first = base_first.to_vec();
        item_first.push(Span {
            text: marker,
            style: marker_style,
        });
        let mut item_rest = prefix.to_vec();
        item_rest.push(Span::plain(" ".repeat(marker_width)));
        if item.blocks.is_empty() {
            out.push(item_first);
        } else {
            layout_blocks(&item.blocks, width, &item_rest, Some(&item_first), out);
        }
    }
}

fn layout_quote(
    inner: &[Block],
    width: usize,
    prefix: &[Span],
    first_prefix: Option<&[Span]>,
    out: &mut Vec<Vec<Span>>,
) {
    let bar = Span {
        text: "│ ".to_string(),
        style: Style {
            dim: true,
            fg: Some(Color::Cyan),
            ..Style::default()
        },
    };
    let mut quote_prefix = prefix.to_vec();
    quote_prefix.push(bar.clone());
    let mut quote_first = first_prefix.unwrap_or(prefix).to_vec();
    quote_first.push(bar);
    if inner.is_empty() {
        out.push(quote_first);
    } else {
        layout_blocks(inner, width, &quote_prefix, Some(&quote_first), out);
    }
}

fn layout_footnote(
    label: &str,
    blocks: &[Block],
    width: usize,
    prefix: &[Span],
    first_prefix: Option<&[Span]>,
    out: &mut Vec<Vec<Span>>,
) {
    let marker = format!("[^{label}]: ");
    let marker_width = marker.width();
    let mut first = first_prefix.unwrap_or(prefix).to_vec();
    first.push(Span {
        text: marker,
        style: Style {
            dim: true,
            ..Style::default()
        },
    });
    let mut rest = prefix.to_vec();
    rest.push(Span::plain(" ".repeat(marker_width)));
    if blocks.is_empty() {
        out.push(first);
    } else {
        layout_blocks(blocks, width, &rest, Some(&first), out);
    }
}

fn layout_table_block(
    table: &Table,
    width: usize,
    prefix: &[Span],
    first_prefix: &[Span],
    out: &mut Vec<Vec<Span>>,
) {
    let available = width
        .saturating_sub(spans_width(prefix).max(spans_width(first_prefix)))
        .max(1);
    for (index, line) in render_table(table, available).into_iter().enumerate() {
        let mut full = if index == 0 {
            first_prefix.to_vec()
        } else {
            prefix.to_vec()
        };
        full.extend(line);
        out.push(full);
    }
}

fn render_table(table: &Table, width: usize) -> Vec<Vec<Span>> {
    let cols = table
        .alignments
        .len()
        .max(table.header.len())
        .max(table.rows.iter().map(Vec::len).max().unwrap_or(0));
    if cols == 0 {
        return Vec::new();
    }
    let mut natural = vec![0usize; cols];
    for (index, cell) in table.header.iter().enumerate() {
        natural[index] = natural[index].max(max_line_width(cell));
    }
    for row in &table.rows {
        for (index, cell) in row.iter().enumerate() {
            natural[index] = natural[index].max(max_line_width(cell));
        }
    }
    for width in &mut natural {
        *width = (*width).max(1);
    }
    let border_extra = 3 * cols + 1;
    let widths = if natural.iter().sum::<usize>() + border_extra <= width {
        natural
    } else {
        let available = width.saturating_sub(border_extra);
        let floors: Vec<usize> = natural.iter().map(|width| (*width).min(3)).collect();
        if available < floors.iter().sum::<usize>() {
            return render_table_records(table, cols, width);
        }
        let mut widths = natural.clone();
        let mut excess = widths.iter().sum::<usize>() - available;
        while excess > 0 {
            let Some((index, _)) = widths
                .iter()
                .enumerate()
                .filter(|(index, width)| **width > floors[*index])
                .max_by_key(|(_, width)| **width)
            else {
                break;
            };
            widths[index] -= 1;
            excess -= 1;
        }
        widths
    };

    let border_style = Style {
        dim: true,
        ..Style::default()
    };
    let mut lines = vec![border_line(&widths, '┌', '┬', '┐', border_style)];
    let header: Vec<Vec<Span>> = (0..cols)
        .map(|index| {
            table
                .header
                .get(index)
                .map(|cell| {
                    cell.iter()
                        .map(|span| Span {
                            text: span.text.clone(),
                            style: span.style.merge(Style {
                                bold: true,
                                ..Style::default()
                            }),
                        })
                        .collect()
                })
                .unwrap_or_default()
        })
        .collect();
    append_table_row(
        &mut lines,
        &header,
        &widths,
        &table.alignments,
        border_style,
    );
    lines.push(border_line(&widths, '├', '┼', '┤', border_style));
    for row in &table.rows {
        let cells: Vec<Vec<Span>> = (0..cols)
            .map(|index| row.get(index).cloned().unwrap_or_default())
            .collect();
        append_table_row(&mut lines, &cells, &widths, &table.alignments, border_style);
    }
    lines.push(border_line(&widths, '└', '┴', '┘', border_style));
    lines
}

fn border_line(widths: &[usize], left: char, middle: char, right: char, style: Style) -> Vec<Span> {
    let mut line = Vec::new();
    push_span(&mut line, left.to_string(), style);
    for (index, width) in widths.iter().enumerate() {
        if index > 0 {
            push_span(&mut line, middle.to_string(), style);
        }
        push_span(&mut line, "─".repeat(width + 2), style);
    }
    push_span(&mut line, right.to_string(), style);
    line
}

fn append_table_row(
    lines: &mut Vec<Vec<Span>>,
    cells: &[Vec<Span>],
    widths: &[usize],
    alignments: &[Alignment],
    border_style: Style,
) {
    let wrapped: Vec<Vec<Vec<Span>>> = cells
        .iter()
        .zip(widths)
        .map(|(spans, width)| wrap_spans(spans, *width))
        .collect();
    let height = wrapped.iter().map(Vec::len).max().unwrap_or(1).max(1);
    for row_index in 0..height {
        let mut line = Vec::new();
        push_span(&mut line, "│".to_string(), border_style);
        for (index, width) in widths.iter().enumerate() {
            push_span(&mut line, " ".to_string(), Style::default());
            let content = wrapped
                .get(index)
                .and_then(|lines| lines.get(row_index))
                .cloned()
                .unwrap_or_default();
            let padding = width.saturating_sub(spans_width(&content));
            let (left_pad, right_pad) =
                match alignments.get(index).copied().unwrap_or(Alignment::None) {
                    Alignment::Right => (padding, 0),
                    Alignment::Center => (padding / 2, padding - padding / 2),
                    Alignment::Left | Alignment::None => (0, padding),
                };
            if left_pad > 0 {
                push_span(&mut line, " ".repeat(left_pad), Style::default());
            }
            line.extend(content);
            if right_pad > 0 {
                push_span(&mut line, " ".repeat(right_pad), Style::default());
            }
            push_span(&mut line, " ".to_string(), Style::default());
            push_span(&mut line, "│".to_string(), border_style);
        }
        lines.push(line);
    }
}

fn render_table_records(table: &Table, cols: usize, width: usize) -> Vec<Vec<Span>> {
    let mut lines = Vec::new();
    for (row_index, row) in table.rows.iter().enumerate() {
        if row_index > 0 {
            lines.push(Vec::new());
        }
        for index in 0..cols {
            let label = table
                .header
                .get(index)
                .map(|spans| plain_text(spans).trim().to_string())
                .unwrap_or_default();
            let mut prefix = Vec::new();
            if !label.is_empty() {
                push_span(
                    &mut prefix,
                    format!("{label}: "),
                    Style {
                        bold: true,
                        ..Style::default()
                    },
                );
            }
            let prefix_width = spans_width(&prefix);
            let available = width.saturating_sub(prefix_width).max(1);
            let cell = row.get(index).cloned().unwrap_or_default();
            for (line_index, part) in wrap_spans(&cell, available).into_iter().enumerate() {
                let mut line = if line_index == 0 {
                    prefix.clone()
                } else {
                    vec![Span::plain(" ".repeat(prefix_width))]
                };
                line.extend(part);
                lines.push(line);
            }
        }
    }
    lines
}

#[derive(Debug)]
enum Token {
    Word {
        text: String,
        style: Style,
        width: usize,
    },
    Space,
    Break,
}

fn wrap_spans(spans: &[Span], width: usize) -> Vec<Vec<Span>> {
    let width = width.max(1);
    let mut lines: Vec<Vec<Span>> = vec![Vec::new()];
    let mut line_width = 0usize;
    let mut pending_space = false;
    for token in tokenize_spans(spans) {
        match token {
            Token::Break => {
                lines.push(Vec::new());
                line_width = 0;
                pending_space = false;
            }
            Token::Space => {
                if line_width > 0 {
                    pending_space = true;
                }
            }
            Token::Word {
                text,
                style,
                width: word_width,
            } => {
                if pending_space && line_width > 0 {
                    if line_width + 1 + word_width <= width {
                        push_span(lines.last_mut().expect("line"), " ", Style::default());
                        line_width += 1;
                    } else {
                        lines.push(Vec::new());
                        line_width = 0;
                    }
                    pending_space = false;
                }
                if line_width > 0 && line_width + word_width > width {
                    lines.push(Vec::new());
                    line_width = 0;
                }
                if line_width == 0 && word_width > width {
                    for ch in text.chars() {
                        let char_width = ch.width().unwrap_or(0);
                        if line_width > 0 && line_width + char_width > width {
                            lines.push(Vec::new());
                            line_width = 0;
                        }
                        push_span(lines.last_mut().expect("line"), ch.to_string(), style);
                        line_width += char_width;
                    }
                } else {
                    push_span(lines.last_mut().expect("line"), text, style);
                    line_width += word_width;
                }
            }
        }
    }
    lines
}

fn tokenize_spans(spans: &[Span]) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut current: Option<(String, Style)> = None;
    for span in spans {
        for ch in span.text.chars() {
            if ch == '\n' {
                flush_word(&mut current, &mut tokens);
                tokens.push(Token::Break);
            } else if ch.is_whitespace() {
                flush_word(&mut current, &mut tokens);
                tokens.push(Token::Space);
            } else {
                let char_width = ch.width().unwrap_or(0);
                if char_width == 0 {
                    match current.as_mut() {
                        Some((text, _)) => text.push(ch),
                        None => current = Some((ch.to_string(), span.style)),
                    }
                } else if char_width > 1 {
                    flush_word(&mut current, &mut tokens);
                    tokens.push(Token::Word {
                        text: ch.to_string(),
                        style: span.style,
                        width: char_width,
                    });
                } else {
                    match current.as_mut() {
                        Some((text, style)) if *style == span.style => text.push(ch),
                        Some(_) => {
                            flush_word(&mut current, &mut tokens);
                            current = Some((ch.to_string(), span.style));
                        }
                        None => current = Some((ch.to_string(), span.style)),
                    }
                }
            }
        }
    }
    flush_word(&mut current, &mut tokens);
    tokens
}

fn flush_word(current: &mut Option<(String, Style)>, tokens: &mut Vec<Token>) {
    if let Some((text, style)) = current.take() {
        let width = text.width();
        tokens.push(Token::Word { text, style, width });
    }
}

fn spans_width(spans: &[Span]) -> usize {
    spans.iter().map(|span| span.text.width()).sum()
}

fn max_line_width(spans: &[Span]) -> usize {
    let mut best = 0usize;
    let mut current = 0usize;
    for span in spans {
        for ch in span.text.chars() {
            if ch == '\n' {
                best = best.max(current);
                current = 0;
            } else {
                current += ch.width().unwrap_or(0);
            }
        }
    }
    best.max(current)
}

fn plain_text(spans: &[Span]) -> String {
    spans.iter().map(|span| span.text.as_str()).collect()
}

fn lines_to_string(lines: &[Vec<Span>], color: bool) -> String {
    let mut out = String::new();
    for line in lines {
        if color {
            for span in line {
                let prefix = span.style.ansi_prefix();
                if prefix.is_empty() {
                    out.push_str(&span.text);
                } else {
                    out.push_str(&prefix);
                    out.push_str(&span.text);
                    out.push_str("\x1b[0m");
                }
            }
        } else {
            for span in line {
                out.push_str(&span.text);
            }
        }
        out.push('\n');
    }
    out
}

/// 终端不能直接输出控制字符：C0/DEL 显示为控制图形字符，C1 显示为替换符。
fn sanitize_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '\n' => out.push('\n'),
            '\t' => out.push_str("    "),
            '\r' => {}
            ch if ch.is_control() => {
                let code = ch as u32;
                if code <= 0x1F {
                    out.push(char::from_u32(0x2400 + code).unwrap_or('�'));
                } else if code == 0x7F {
                    out.push('␡');
                } else {
                    out.push('�');
                }
            }
            ch => out.push(ch),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use unicode_width::UnicodeWidthStr;

    fn plain(markdown: &str, width: usize) -> String {
        render(markdown, width, false)
    }

    #[test]
    fn renders_blocks_and_inline_styles() {
        let markdown = "# 标题\n\n正文 **粗体** *斜体* `代码` ~~删除~~\n";
        assert_eq!(plain(markdown, 80), "标题\n\n正文 粗体 斜体 代码 删除\n");
        let colored = render(
            "# 标题\n\n正文 **粗体** *斜体* `代码` ~~删除~~ [链接](https://example.com)\n",
            80,
            true,
        );
        for needle in [
            "\x1b[1;4m标题\x1b[0m",
            "\x1b[1m粗体\x1b[0m",
            "\x1b[3m斜体\x1b[0m",
            "\x1b[33m代码\x1b[0m",
            "\x1b[9m删除\x1b[0m",
            "\x1b[4;36m链接\x1b[0m",
            " \x1b[2m(https://example.com)\x1b[0m",
        ] {
            assert!(colored.contains(needle), "缺少 {needle:?}:\n{colored:?}");
        }
    }

    #[test]
    fn wraps_cjk_and_long_words_at_display_width() {
        let out = plain("这是一段很长的中文说明文字，用来验证按显示宽度换行。", 10);
        assert!(out.lines().count() > 1);
        for line in out.lines() {
            assert!(line.width() <= 10, "行超宽: {line:?}");
        }
        let out = plain("supercalifragilisticexpialidocious", 8);
        assert!(out.lines().count() > 1);
        for line in out.lines() {
            assert!(line.width() <= 8, "行超宽: {line:?}");
        }
    }

    #[test]
    fn renders_lists_tasks_and_nesting() {
        let markdown = "- 第一项\n- [x] 已完成\n- [ ] 待办\n  - 嵌套项\n\n1. 一\n2. 二\n";
        let out = plain(markdown, 40);
        for needle in [
            "• 第一项",
            "☑ 已完成",
            "☐ 待办",
            "  • 嵌套项",
            "1. 一",
            "2. 二",
        ] {
            assert!(out.contains(needle), "缺少 {needle:?}:\n{out}");
        }
    }

    #[test]
    fn highlights_shell_code_blocks() {
        let markdown = "```bash\n# 注释\necho $HOME\n```\n";
        assert_eq!(plain(markdown, 80), "# 注释\necho $HOME\n");
        let colored = render(markdown, 80, true);
        assert!(colored.contains("\x1b[2;32m# 注释\x1b[0m"), "{colored:?}");
        assert!(colored.contains("\x1b[1;34mecho\x1b[0m"), "{colored:?}");
        assert!(colored.contains("\x1b[35m$HOME\x1b[0m"), "{colored:?}");
        assert!(!colored.contains("```"));
    }

    #[test]
    fn renders_tables_with_cjk_and_narrow_fallback() {
        let markdown = "| 名称 | 说明 |\n|:---|---:|\n| ls | 列出目录 |\n| grep | 递归搜索 |\n";
        let out = plain(markdown, 80);
        for line in out.lines() {
            assert!(line.width() <= 80, "行超宽: {line:?}");
        }
        for needle in [
            "┌",
            "┬",
            "┐",
            "├",
            "┼",
            "┤",
            "└",
            "┴",
            "┘",
            "名称",
            "列出目录",
        ] {
            assert!(out.contains(needle), "缺少 {needle:?}:\n{out}");
        }
        let narrow = plain(markdown, 10);
        assert!(narrow.contains("名称: ls"), "{narrow}");
        assert!(narrow.contains("说明: 列出"), "{narrow}");
        for line in narrow.lines() {
            assert!(line.width() <= 10, "行超宽: {line:?}");
        }
    }

    #[test]
    fn sanitizes_control_characters_and_dangerous_links() {
        let markdown = "正文 \x1b[31m红\x1b[0m\n\n```bash\necho \x1b[2J\n```\n\n[危险](javascript:alert(1)) [安全](https://example.com)\n";
        let out = plain(markdown, 80);
        assert!(!out.contains('\x1b'), "{out:?}");
        assert!(out.contains('␛'), "{out:?}");
        assert!(!out.contains("javascript"), "{out}");
        assert!(out.contains("(https://example.com)"), "{out}");
        let url_with_escape = plain("[x](https://example.com/\x1b[31m)", 80);
        assert!(!url_with_escape.contains('\x1b'), "{url_with_escape:?}");
    }

    #[test]
    fn renders_quotes_rules_and_footnotes() {
        let markdown = "> 引用\n\n---\n\n脚注[^1]\n\n[^1]: 内容\n";
        let out = plain(markdown, 40);
        for needle in ["│ 引用", "─", "脚注[^1]", "[^1]: 内容"] {
            assert!(out.contains(needle), "缺少 {needle:?}:\n{out}");
        }
    }

    #[test]
    fn plain_output_never_contains_escape_sequences() {
        let markdown = "# 标题\n\n- **粗体**\n\n```bash\necho ok\n```\n";
        assert!(!plain(markdown, 40).contains('\x1b'));
        assert!(render(markdown, 40, true).contains('\x1b'));
    }
}
