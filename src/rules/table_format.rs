use super::{FixStage, Fixable, Rule};
use crate::{document::Document, line_kind::LineKind, noqa::NoqaMap, violation::Violation};
use std::ops::Range;
use unicode_width::UnicodeWidthStr;

/// A horizontal rule of the table. Like Org (`org-table-hline-regexp`), only
/// the start of the row counts: guessing from its characters would turn a
/// row of empty or `-` cells into a rule, and `--fix` would erase it.
fn is_separator_row(line: &str) -> bool {
    line.trim_start().starts_with("|-")
}

fn leading_whitespace(line: &str) -> &str {
    &line[..line.len() - line.trim_start().len()]
}

/// Indentation shared by every row of the table.
///
/// The table belongs to the element it is indented under (a list item for
/// instance), so it must keep that indentation. Like Emacs, the first row
/// decides it.
fn table_indent<'doc>(lines: &'doc [String], block: &Range<usize>) -> &'doc str {
    leading_whitespace(&lines[block.start])
}

fn parse_cells(line: &str) -> Vec<String> {
    let trimmed_row = line.trim_start();
    let without_prefix = trimmed_row.strip_prefix('|').unwrap_or(trimmed_row);
    let inner = without_prefix.strip_suffix('|').unwrap_or(without_prefix);
    inner
        .split('|')
        .map(|cell_text| cell_text.to_string())
        .collect()
}

fn collect_table_blocks(doc: &Document) -> Vec<Range<usize>> {
    let lines = &doc.lines;
    let line_kinds = doc.line_kinds();
    let is_org_table_row = |idx: usize| line_kinds[idx] == LineKind::TableRow;

    let mut blocks = Vec::new();
    let mut idx = 0;
    while idx < lines.len() {
        if is_org_table_row(idx) {
            let start = idx;
            while idx < lines.len() && is_org_table_row(idx) {
                idx += 1;
            }
            blocks.push(start..idx);
        } else {
            idx += 1;
        }
    }
    blocks
}

fn compute_col_widths(lines: &[String], block: &Range<usize>) -> Vec<usize> {
    let mut widths: Vec<usize> = Vec::new();
    for line in &lines[block.start..block.end] {
        if is_separator_row(line) {
            continue;
        }
        for (col, cell) in parse_cells(line).iter().enumerate() {
            // Columns are measured in display width, like Emacs does when it aligns
            // a table: byte length miscounts accents, char count miscounts CJK.
            let content_width = cell.trim().width();
            if col >= widths.len() {
                widths.resize(col + 1, 0);
            }
            if content_width > widths[col] {
                widths[col] = content_width;
            }
        }
    }
    widths
}

fn format_data_row(cells: &[String], widths: &[usize]) -> String {
    let mut out = String::from("|");
    for (col, &col_width) in widths.iter().enumerate() {
        let content = cells
            .get(col)
            .map(|raw_cell| raw_cell.trim().to_string())
            .unwrap_or_default();
        // `format!` pads by char count, which is not the display width.
        let padding = " ".repeat(col_width.saturating_sub(content.width()));
        out.push_str(&format!(" {content}{padding} |"));
    }
    out
}

fn format_separator_row(widths: &[usize]) -> String {
    let mut out = String::from("|");
    for (col_idx, &col_width) in widths.iter().enumerate() {
        out.push_str(&"-".repeat(col_width + 2));
        if col_idx + 1 < widths.len() {
            out.push('+');
        }
    }
    out.push('|');
    out
}

pub struct TableFormat;

impl Rule for TableFormat {
    fn id(&self) -> &str {
        "ORG012"
    }
    fn description(&self) -> &str {
        "Table columns must have uniform width with at least one space of padding"
    }

    fn check(&self, doc: &Document) -> Vec<Violation> {
        let mut violations = Vec::new();
        for block in collect_table_blocks(doc) {
            let widths = compute_col_widths(&doc.lines, &block);
            if widths.is_empty() {
                continue;
            }
            let indent = table_indent(&doc.lines, &block);
            for line_idx in block {
                let line = &doc.lines[line_idx];
                let line_no = line_idx + 1;
                if leading_whitespace(line) != indent {
                    violations.push(Violation::new(
                        self.id(),
                        line_no,
                        "Row indentation differs from the first row of the table",
                    ));
                }
                if is_separator_row(line) {
                    if line.trim_start() != format_separator_row(&widths) {
                        violations.push(Violation::new(
                            self.id(),
                            line_no,
                            "Separator row is not in canonical form",
                        ));
                    }
                } else {
                    let cells = parse_cells(line);
                    for (col, &col_width) in widths.iter().enumerate() {
                        let cell = cells
                            .get(col)
                            .map(|raw_cell| raw_cell.as_str())
                            .unwrap_or("");
                        if !cell.trim().is_empty()
                            && (!cell.starts_with(' ') || !cell.ends_with(' '))
                        {
                            violations.push(Violation::new(
                                self.id(),
                                line_no,
                                format!("Column {} cell missing surrounding spaces", col + 1),
                            ));
                            break;
                        }
                        if cell.width() != col_width + 2 {
                            violations.push(Violation::new(
                                self.id(),
                                line_no,
                                format!(
                                    "Column {} cell width {} != expected {}",
                                    col + 1,
                                    cell.width(),
                                    col_width + 2
                                ),
                            ));
                            break;
                        }
                    }
                }
            }
        }
        violations
    }

    fn as_fixable(&self) -> Option<&dyn Fixable> {
        Some(self)
    }
}

impl Fixable for TableFormat {
    fn stage(&self) -> FixStage {
        FixStage::Layout
    }

    fn fix(&self, doc: &mut Document, noqa: &NoqaMap) -> usize {
        let blocks = collect_table_blocks(doc);
        let mut count = 0;
        for block in blocks {
            let widths = compute_col_widths(&doc.lines, &block);
            if widths.is_empty() {
                continue;
            }
            let indent = table_indent(&doc.lines, &block).to_string();
            for line_idx in block {
                if noqa.is_disabled(self.id(), Some(line_idx + 1)) {
                    continue;
                }
                let formatted_row = if is_separator_row(&doc.lines[line_idx]) {
                    format_separator_row(&widths)
                } else {
                    let cells = parse_cells(&doc.lines[line_idx]);
                    format_data_row(&cells, &widths)
                };
                let new_line = format!("{indent}{formatted_row}");
                if new_line != doc.lines[line_idx] {
                    doc.lines[line_idx] = new_line;
                    count += 1;
                }
            }
        }
        count
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Document;
    use std::path::PathBuf;

    fn doc(src: &str) -> Document {
        Document::from_content(PathBuf::from("test.org"), src.to_string())
    }

    #[test]
    fn canonical_no_violations() {
        let document = doc("| foo | bar |\n|-----+-----|\n| baz | qux |\n");
        assert_eq!(TableFormat.check(&document), vec![]);
        let mut document = document;
        assert_eq!(TableFormat.fix(&mut document, &NoqaMap::default()), 0);
    }

    #[test]
    fn missing_left_space() {
        let document = doc("|foo | bar |\n");
        assert_eq!(
            TableFormat.check(&document),
            vec![Violation::new(
                "ORG012",
                1,
                "Column 1 cell missing surrounding spaces"
            )]
        );
    }

    #[test]
    fn missing_right_space() {
        let document = doc("| foo| bar |\n");
        assert_eq!(
            TableFormat.check(&document),
            vec![Violation::new(
                "ORG012",
                1,
                "Column 1 cell missing surrounding spaces"
            )]
        );
    }

    #[test]
    fn unequal_widths() {
        let document = doc("| foo |\n| a longer value |\n");
        let expected = vec![Violation::new(
            "ORG012",
            1,
            "Column 1 cell width 5 != expected 16",
        )];
        assert_eq!(TableFormat.check(&document), expected);
    }

    #[test]
    fn fix_normalizes_padding() {
        let mut document = doc("|foo|bar|\n");
        let count = TableFormat.fix(&mut document, &NoqaMap::default());
        assert_eq!(
            (count, document.lines),
            (1, vec!["| foo | bar |".to_string()])
        );
    }

    #[test]
    fn fix_normalizes_widths() {
        let mut document = doc("| Name | Value |\n| x | 123456 |\n");
        TableFormat.fix(&mut document, &NoqaMap::default());
        assert_eq!(
            document.lines,
            vec!["| Name | Value  |", "| x    | 123456 |"]
        );
    }

    #[test]
    fn fix_normalizes_separator() {
        let mut document = doc("| foo | bar |\n|--+--|\n| baz | qux |\n");
        TableFormat.fix(&mut document, &NoqaMap::default());
        assert_eq!(
            document.lines,
            vec!["| foo | bar |", "|-----+-----|", "| baz | qux |"]
        );
    }

    #[test]
    fn multi_table_file() {
        let mut document = doc("| a | b |\n| c | d |\n\n| x | y |\n| z | w |\n");
        let count = TableFormat.fix(&mut document, &NoqaMap::default());
        assert_eq!(count, 0); // already canonical
        let document2 = doc("|a|b|\n|c|d|\n\nnot a table\n|x|y|\n");
        let expected = vec![
            Violation::new("ORG012", 1, "Column 1 cell missing surrounding spaces"),
            Violation::new("ORG012", 2, "Column 1 cell missing surrounding spaces"),
            Violation::new("ORG012", 5, "Column 1 cell missing surrounding spaces"),
        ];
        assert_eq!(TableFormat.check(&document2), expected);
    }

    #[test]
    fn empty_cell_handling() {
        let mut document = doc("| foo |  |\n| bar | baz |\n");
        TableFormat.fix(&mut document, &NoqaMap::default());
        assert_eq!(document.lines, vec!["| foo |     |", "| bar | baz |"]);
    }

    #[test]
    fn single_column_no_plus() {
        let mut document = doc("| only column |\n|---|\n| data |\n");
        TableFormat.fix(&mut document, &NoqaMap::default());
        assert_eq!(
            document.lines,
            vec!["| only column |", "|-------------|", "| data        |"]
        );
    }

    #[test]
    fn separator_rows_start_with_pipe_dash() {
        // As for Org (`org-table-hline-regexp`), only the start of the row
        // counts: `|-5 | 3 |` is a rule, a row of `-` cells is data.
        let rows = [
            "|---+---|",
            "  |-",
            "| - | - |",
            "|   |   |",
            "|",
            "|+--+|",
            "|-5 | 3 |",
        ];

        let are_separators = rows.map(is_separator_row);

        assert_eq!(
            are_separators,
            [true, true, false, false, false, false, true]
        );
    }

    #[test]
    fn rows_of_empty_or_dash_cells_are_data() {
        let content = "| a | b |\n|   |   |\n| - | - |\n| c | d |\n";
        let mut document = doc(content);

        let violations = TableFormat.check(&document);
        let fix_count = TableFormat.fix(&mut document, &NoqaMap::default());

        assert_eq!(
            (violations, fix_count, document.content()),
            (vec![], 0, content.to_string())
        );
    }

    #[test]
    fn fix_returns_line_count() {
        let mut document = doc("|a|\n|b|\n|c|\n");
        let count = TableFormat.fix(&mut document, &NoqaMap::default());
        assert_eq!(count, 3);
    }

    #[test]
    fn non_table_ignored() {
        let document = doc("* Heading\n\nSome text here.\n\n** Subsection\n");
        assert_eq!(TableFormat.check(&document), vec![]);
        let mut document = document;
        assert_eq!(TableFormat.fix(&mut document, &NoqaMap::default()), 0);
    }

    #[test]
    fn ignores_pipes_in_src_block() {
        let content = "#+BEGIN_SRC sh\n|cat file|\n#+END_SRC\n";
        let mut document = doc(content);

        assert_eq!(TableFormat.check(&document), vec![]);
        assert_eq!(TableFormat.fix(&mut document, &NoqaMap::default()), 0);
    }

    #[test]
    fn accented_table_fix_is_idempotent() {
        let mut document = doc("| é | ab |\n| x | y |\n");

        TableFormat.fix(&mut document, &NoqaMap::default());

        assert_eq!(document.lines, vec!["| é | ab |", "| x | y  |"]);
        assert_eq!(TableFormat.check(&document), vec![]);
    }

    #[test]
    fn wide_characters_use_two_columns() {
        let mut document = doc("| 日本 | b |\n| x | y |\n");

        TableFormat.fix(&mut document, &NoqaMap::default());

        assert_eq!(document.lines, vec!["| 日本 | b |", "| x    | y |"]);
        assert_eq!(TableFormat.check(&document), vec![]);
    }

    #[test]
    fn aligned_accented_table_is_clean() {
        let document = doc("| café | b |\n|------+---|\n| x    | y |\n");
        assert_eq!(TableFormat.check(&document), vec![]);
    }

    #[test]
    fn fix_keeps_table_indentation() {
        let mut document = doc("- item\n  | a | b |\n  | cc | d |\n");

        TableFormat.fix(&mut document, &NoqaMap::default());

        assert_eq!(
            document.lines,
            vec!["- item", "  | a  | b |", "  | cc | d |"]
        );
        assert_eq!(TableFormat.check(&document), vec![]);
    }

    #[test]
    fn fix_aligns_rows_on_first_row_indentation() {
        let mut document = doc("  | a | b |\n  |---+---|\n| c | d |\n");

        TableFormat.fix(&mut document, &NoqaMap::default());

        assert_eq!(
            document.lines,
            vec!["  | a | b |", "  |---+---|", "  | c | d |"]
        );
    }

    #[test]
    fn detects_inconsistent_row_indentation() {
        let document = doc("  | a | b |\n| c | d |\n");
        let expected = vec![Violation::new(
            "ORG012",
            2,
            "Row indentation differs from the first row of the table",
        )];
        assert_eq!(TableFormat.check(&document), expected);
    }
}
