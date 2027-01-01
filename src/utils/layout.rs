//! 终端列布局：列内纵向填充，对齐 `ls`。

use unicode_width::UnicodeWidthStr;

const COLUMN_GAP: usize = 2;

/// 终端宽度：`COLUMNS` > 内核报告的真实尺寸 > 80；0 列视为无效。
pub fn terminal_width() -> usize {
    let columns = std::env::var("COLUMNS")
        .ok()
        .and_then(|value| value.trim().parse::<usize>().ok());
    let reported =
        terminal_size::terminal_size().map(|(terminal_size::Width(width), _)| usize::from(width));
    let usable = |width: usize| (width > 0).then_some(width);
    columns
        .and_then(usable)
        .or_else(|| reported.and_then(usable))
        .unwrap_or(80)
}

/// 把条目排成多列文本（每行以 `\n` 结尾，无行尾空格）；`items` 应已排序。
pub fn format_columns(items: &[String], width: usize) -> String {
    if items.is_empty() {
        return String::new();
    }

    let (rows, columns) = best_layout(items, width);
    let widths = column_widths(items, columns, rows);
    let mut output = String::new();
    for row in 0..rows {
        let mut line = String::new();
        for (column, column_width) in widths.iter().enumerate() {
            let Some(item) = items.get(column * rows + row) else {
                continue;
            };
            if !line.is_empty() {
                line.push_str(&" ".repeat(COLUMN_GAP));
            }
            line.push_str(item);
            if column + 1 < columns {
                line.push_str(&" ".repeat(column_width.saturating_sub(display_width(item))));
            }
        }
        output.push_str(line.trim_end());
        output.push('\n');
    }
    output
}

/// 行数越少越紧凑，取第一个能装进 `width` 的方案。
fn best_layout(items: &[String], width: usize) -> (usize, usize) {
    for rows in 1..=items.len() {
        let columns = items.len().div_ceil(rows);
        if total_width(&column_widths(items, columns, rows)) <= width {
            return (rows, columns);
        }
    }
    (items.len(), 1)
}

fn column_widths(items: &[String], columns: usize, rows: usize) -> Vec<usize> {
    (0..columns)
        .map(|column| {
            let start = column * rows;
            let end = ((column + 1) * rows).min(items.len());
            items.get(start..end).map_or(0, |slice| {
                slice
                    .iter()
                    .map(|item| display_width(item))
                    .max()
                    .unwrap_or(0)
            })
        })
        .collect()
}

fn total_width(widths: &[usize]) -> usize {
    widths.iter().sum::<usize>() + COLUMN_GAP * widths.len().saturating_sub(1)
}

fn display_width(text: &str) -> usize {
    text.width()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn items(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| value.to_string()).collect()
    }
    #[test]
    fn formats_columns_like_ls_without_trailing_spaces() {
        assert_eq!(format_columns(&[], 80), "");
        assert_eq!(format_columns(&items(&["a", "b", "c"]), 10), "a  b  c\n");
        assert_eq!(
            format_columns(&items(&["aa", "bb", "cc", "dd"]), 8),
            "aa  cc\nbb  dd\n"
        );
        assert_eq!(
            format_columns(&items(&["aa", "bb", "cc", "dd"]), 5),
            "aa\nbb\ncc\ndd\n"
        );
        assert_eq!(
            format_columns(&items(&["a", "bbbb", "cc", "d"]), 12),
            "a     cc\nbbbb  d\n"
        );
        assert_eq!(
            format_columns(&items(&["a-very-long-command-name"]), 5),
            "a-very-long-command-name\n"
        );
        for line in format_columns(&items(&["aa", "bb", "cc", "dd", "ee"]), 8).lines() {
            assert_eq!(line, line.trim_end());
        }
        assert_eq!(
            format_columns(&items(&["ls", "中文", "grep", "git"]), 12),
            "ls    grep\n中文  git\n"
        );
    }
}
