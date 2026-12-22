use super::{FixStage, Fixable, Rule};
use crate::{
    document::Document,
    inline_markup::{hidden_link_ranges, verbatim_markup_end},
    line_kind::LineKind,
    noqa::NoqaMap,
    violation::Violation,
};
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

/// Narrowest column Emacs makes: an empty column stays one space wide.
const MIN_COLUMN_WIDTH: usize = 1;

/// Share of numbers from which Emacs aligns a column to the right
/// (`org-table-number-fraction`).
const NUMBER_FRACTION: f64 = 0.5;

/// Characters allowed before the first digit of a number, then after it, in
/// the main form of `org-table-number-regexp`: `-1.5`, `12%`, `3:45`, `1e5`.
const NUMBER_PREFIX_CHARS: [char; 4] = ['-', '+', '^', '.'];
const NUMBER_SUFFIX_CHARS: [char; 11] = ['-', '+', '^', '.', 'e', 'd', 'x', '(', ')', '%', ':'];

/// Where Emacs puts the content of a cell in its column (`org-table-align`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Alignment {
    Left,
    Right,
    Center,
}

/// Whether Emacs counts the cell as a number, as `org-table-number-regexp`
/// does it, ignoring case.
fn is_number(content: &str) -> bool {
    let lowered = content.to_ascii_lowercase();
    let unprefixed = lowered.strip_prefix(['<', '>']).unwrap_or(&lowered);
    is_decimal(unprefixed)
        || is_hexadecimal(unprefixed)
        || is_radix_number(unprefixed)
        || matches!(lowered.as_str(), "nan" | "inf" | "-inf" | "+inf" | "uinf")
}

fn is_decimal(text: &str) -> bool {
    let Some(first_digit_idx) = text.find(|ch: char| ch.is_ascii_digit()) else {
        return false;
    };

    let (before_digit, from_digit) = text.split_at(first_digit_idx);
    before_digit
        .chars()
        .all(|ch| NUMBER_PREFIX_CHARS.contains(&ch))
        && from_digit
            .chars()
            .all(|ch| ch.is_ascii_digit() || NUMBER_SUFFIX_CHARS.contains(&ch))
}

/// `0x1f`, with an optional sign.
fn is_hexadecimal(text: &str) -> bool {
    let unsigned = text.strip_prefix(['-', '+']).unwrap_or(text);
    unsigned.strip_prefix("0x").is_some_and(|digits| {
        !digits.is_empty() && digits.chars().all(|ch| ch.is_ascii_hexdigit() || ch == '.')
    })
}

/// `16#ff`: digits in the radix given before `#`, with an optional sign.
fn is_radix_number(text: &str) -> bool {
    let unsigned = text.strip_prefix(['-', '+']).unwrap_or(text);
    let Some((radix, digits)) = unsigned.split_once('#') else {
        return false;
    };

    !radix.is_empty()
        && radix.chars().all(|ch| ch.is_ascii_digit())
        && !digits.is_empty()
        && digits
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '.')
}

/// Alignment set by a cookie cell such as `<r>` or `<c10>`. Emacs reads its
/// letter ignoring case, but only knows the lowercase ones: `<R>` and `<C>`
/// align to the left.
fn cookie_alignment(content: &str) -> Option<Alignment> {
    let inner = content.strip_prefix('<')?.strip_suffix('>')?;
    let mut chars = inner.chars();
    let letter = chars.next()?;
    if !chars.all(|ch| ch.is_ascii_digit()) {
        return None;
    }

    match letter {
        'r' => Some(Alignment::Right),
        'c' => Some(Alignment::Center),
        'l' | 'L' | 'R' | 'C' => Some(Alignment::Left),
        _ => None,
    }
}

/// Alignment Emacs gives a column: the one of its first cookie, else right
/// when at least half of its filled cells are numbers, else left.
fn column_alignment<'cell>(contents: impl Iterator<Item = &'cell str>) -> Alignment {
    let mut filled_count = 0;
    let mut number_count = 0;

    for content in contents.filter(|content| !content.is_empty()) {
        if let Some(alignment) = cookie_alignment(content) {
            return alignment;
        }
        filled_count += 1;
        if is_number(content) {
            number_count += 1;
        }
    }

    if number_count as f64 >= NUMBER_FRACTION * filled_count as f64 {
        Alignment::Right
    } else {
        Alignment::Left
    }
}

fn column_alignments(
    lines: &[String],
    block: &Range<usize>,
    column_count: usize,
    parser: CellParser,
) -> Vec<Alignment> {
    let rows: Vec<Vec<Cell>> = lines[block.clone()]
        .iter()
        .filter(|line| !is_separator_row(line))
        .map(|line| parser.parse(line))
        .collect();

    (0..column_count)
        .map(|col| column_alignment(rows.iter().map(|cells| row_cell(cells, col).content())))
        .collect()
}

/// Cell of a row, spaces around its content included.
struct Cell<'row> {
    text: &'row str,
    /// Columns the cell takes on screen.
    width: usize,
}

impl Cell<'_> {
    const EMPTY: Cell<'static> = Cell { text: "", width: 0 };

    fn content(&self) -> &str {
        self.text.trim()
    }

    /// Columns the content takes on screen. The spaces around it are always
    /// displayed, whatever is hidden inside.
    fn content_width(&self) -> usize {
        self.width - (self.text.width() - self.content().width())
    }
}

/// What Emacs hides in a row when links show their description only.
struct HiddenMarkup {
    link_ranges: Vec<Range<usize>>,
    /// `=verbatim=` and `~code~`, where the markup of a link stays visible.
    verbatim_ranges: Vec<Range<usize>>,
}

impl HiddenMarkup {
    fn of_row(row: &str) -> Self {
        let link_ranges = hidden_link_ranges(row);
        // Most rows have no link, hence nothing hidden to reveal.
        let verbatim_ranges = if link_ranges.is_empty() {
            vec![]
        } else {
            row.char_indices()
                .filter_map(|(start, _)| Some(start..verbatim_markup_end(row, start)?))
                // Unlike a link, verbatim text cannot span cells.
                .filter(|range| !row[range.clone()].contains('|'))
                .collect()
        };

        Self {
            link_ranges,
            verbatim_ranges,
        }
    }

    fn is_hidden(&self, idx: usize) -> bool {
        self.link_ranges.iter().any(|range| range.contains(&idx))
            && !self
                .verbatim_ranges
                .iter()
                .any(|range| range.contains(&idx))
    }
}

/// How the text of a table is measured.
#[derive(Debug, Clone, Copy)]
struct CellParser {
    has_descriptive_links: bool,
}

impl CellParser {
    fn parse<'row>(&self, line: &'row str) -> Vec<Cell<'row>> {
        let row = line.trim_start();
        let without_prefix = row.strip_prefix('|').unwrap_or(row);
        let inner = without_prefix.strip_suffix('|').unwrap_or(without_prefix);
        let hidden = self
            .has_descriptive_links
            .then(|| HiddenMarkup::of_row(row));

        let mut cell_start = row.len() - without_prefix.len();
        let mut cells = Vec::new();
        for text in inner.split('|') {
            let width = match &hidden {
                Some(hidden) => displayed_width(text, cell_start, hidden),
                None => text.width(),
            };
            cells.push(Cell { text, width });
            cell_start += text.len() + 1;
        }
        cells
    }
}

/// Width of the cell starting at `cell_start` in its row, without its hidden
/// parts.
///
/// Like Emacs when it aligns a table, in display width: byte length
/// miscounts accents, char count miscounts CJK.
fn displayed_width(text: &str, cell_start: usize, hidden: &HiddenMarkup) -> usize {
    text.char_indices()
        .filter(|(idx, _)| !hidden.is_hidden(cell_start + idx))
        .map(|(_, ch)| ch)
        .collect::<String>()
        .width()
}

fn row_cell<'cells, 'row>(cells: &'cells [Cell<'row>], col: usize) -> &'cells Cell<'row> {
    cells.get(col).unwrap_or(&Cell::EMPTY)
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

fn compute_col_widths(lines: &[String], block: &Range<usize>, parser: CellParser) -> Vec<usize> {
    let mut widths: Vec<usize> = Vec::new();
    for line in &lines[block.start..block.end] {
        if is_separator_row(line) {
            continue;
        }
        for (col, cell) in parser.parse(line).iter().enumerate() {
            let content_width = cell.content_width();
            if col >= widths.len() {
                widths.resize(col + 1, MIN_COLUMN_WIDTH);
            }
            if content_width > widths[col] {
                widths[col] = content_width;
            }
        }
    }
    widths
}

/// What is wrong with a cell, if anything. Where its content sits is free:
/// a table Emacs aligned, numbers to the right, is correct.
fn cell_problem(cell: &Cell, col: usize, col_width: usize) -> Option<String> {
    if !cell.content().is_empty() && (!cell.text.starts_with(' ') || !cell.text.ends_with(' ')) {
        return Some(format!(
            "Column {} cell missing surrounding spaces",
            col + 1
        ));
    }

    let expected_width = col_width + 2;
    (cell.width != expected_width).then(|| {
        format!(
            "Column {} cell width {} != expected {expected_width}",
            col + 1,
            cell.width
        )
    })
}

fn is_data_row_formatted(line: &str, cells: &[Cell], indent: &str, widths: &[usize]) -> bool {
    leading_whitespace(line) == indent
        && widths
            .iter()
            .enumerate()
            .all(|(col, &col_width)| cell_problem(row_cell(cells, col), col, col_width).is_none())
}

/// A cell as Emacs writes it (`org-table--align-field`): a space on each
/// side, and the padding after the content, before it, or split around it
/// with the larger half after.
fn format_cell(cell: &Cell, width: usize, alignment: Alignment) -> String {
    // `format!` pads by char count, which is not the display width.
    let padding = width.saturating_sub(cell.content_width());
    let padding_before = match alignment {
        Alignment::Left => 0,
        Alignment::Right => padding,
        Alignment::Center => padding / 2,
    };
    let padding_after = padding - padding_before;
    format!(
        " {}{}{} ",
        " ".repeat(padding_before),
        cell.content(),
        " ".repeat(padding_after)
    )
}

/// The row with its faulty cells written as Emacs writes them. The other
/// cells stay as they are: `--fix` must not undo what `--check` accepts.
fn format_data_row(cells: &[Cell], widths: &[usize], alignments: &[Alignment]) -> String {
    let mut row = String::from("|");
    for (col, &col_width) in widths.iter().enumerate() {
        let cell = row_cell(cells, col);
        if cell_problem(cell, col, col_width).is_some() {
            row.push_str(&format_cell(cell, col_width, alignments[col]));
        } else {
            row.push_str(cell.text);
        }
        row.push('|');
    }
    row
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

pub struct TableFormat {
    /// Measure links by what Emacs displays of them, their description, as
    /// `org-link-descriptive` (the default) makes it do.
    pub has_descriptive_links: bool,
}

impl Default for TableFormat {
    fn default() -> Self {
        Self {
            has_descriptive_links: true,
        }
    }
}

impl TableFormat {
    fn cell_parser(&self) -> CellParser {
        CellParser {
            has_descriptive_links: self.has_descriptive_links,
        }
    }
}

impl Rule for TableFormat {
    fn id(&self) -> &str {
        "ORG012"
    }
    fn description(&self) -> &str {
        "Table columns must have uniform width with at least one space of padding"
    }

    fn check(&self, doc: &Document) -> Vec<Violation> {
        let parser = self.cell_parser();
        let mut violations = Vec::new();
        for block in collect_table_blocks(doc) {
            let widths = compute_col_widths(&doc.lines, &block, parser);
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
                    let cells = parser.parse(line);
                    let first_problem = widths.iter().enumerate().find_map(|(col, &col_width)| {
                        cell_problem(row_cell(&cells, col), col, col_width)
                    });
                    if let Some(message) = first_problem {
                        violations.push(Violation::new(self.id(), line_no, message));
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
        let parser = self.cell_parser();
        let blocks = collect_table_blocks(doc);
        let mut count = 0;
        for block in blocks {
            let widths = compute_col_widths(&doc.lines, &block, parser);
            if widths.is_empty() {
                continue;
            }
            let alignments = column_alignments(&doc.lines, &block, widths.len(), parser);
            let indent = table_indent(&doc.lines, &block).to_string();
            for line_idx in block {
                if noqa.is_disabled(self.id(), Some(line_idx + 1)) {
                    continue;
                }
                let line = &doc.lines[line_idx];
                let formatted_row = if is_separator_row(line) {
                    format_separator_row(&widths)
                } else {
                    let cells = parser.parse(line);
                    if is_data_row_formatted(line, &cells, &indent, &widths) {
                        continue;
                    }
                    format_data_row(&cells, &widths, &alignments)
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

    /// Tables as written by hand, and as `org-table-align` (Org 9.7) aligns
    /// them: mostly numeric columns to the right, `<c>` and `<r>` cookies
    /// (`<R>` aligns to the left in Emacs), empty columns one space wide.
    const UNALIGNED_TABLES: &str = concat!(
        "| a |\n",
        "|-\n",
        "| 12 |\n",
        "| 3 |\n",
        "\n",
        "| abc | x |\n",
        "| 1 | y |\n",
        "\n",
        "| abc | x |\n",
        "| de | y |\n",
        "| 1 | z |\n",
        "\n",
        "| abc |\n",
        "|  |\n",
        "| 1 |\n",
        "\n",
        "| <c> | <r> | <l> |\n",
        "| abcdef | x | 12 |\n",
        "| y | yy | 3 |\n",
        "\n",
        "| <R> | <C> |\n",
        "| abc | abc |\n",
        "| x | x |\n",
        "\n",
        "| a |  |\n",
        "| b | |\n",
        "\n",
        "| NAN | 1X |\n",
        "| 12345 | 12345 |\n",
        "\n",
        "| Name | Qty |\n",
        "|-\n",
        "| apple | 3 |\n",
        "| pear | 12 |\n",
        "|-\n",
        "| total | 15 |\n",
        "\n",
        "  | indented | 1 |\n",
        "  | x | 22 |\n",
    );

    const TABLES_ALIGNED_BY_EMACS: &str = concat!(
        "|  a |\n",
        "|----|\n",
        "| 12 |\n",
        "|  3 |\n",
        "\n",
        "| abc | x |\n",
        "|   1 | y |\n",
        "\n",
        "| abc | x |\n",
        "| de  | y |\n",
        "| 1   | z |\n",
        "\n",
        "| abc |\n",
        "|     |\n",
        "|   1 |\n",
        "\n",
        "|  <c>   | <r> | <l> |\n",
        "| abcdef |   x | 12  |\n",
        "|   y    |  yy | 3   |\n",
        "\n",
        "| <R> | <C> |\n",
        "| abc | abc |\n",
        "| x   | x   |\n",
        "\n",
        "| a |   |\n",
        "| b |   |\n",
        "\n",
        "|   NAN |    1X |\n",
        "| 12345 | 12345 |\n",
        "\n",
        "| Name  | Qty |\n",
        "|-------+-----|\n",
        "| apple |   3 |\n",
        "| pear  |  12 |\n",
        "|-------+-----|\n",
        "| total |  15 |\n",
        "\n",
        "  | indented |  1 |\n",
        "  | x        | 22 |\n",
    );

    #[test]
    fn tables_aligned_by_emacs_are_left_untouched() {
        let mut document = doc(TABLES_ALIGNED_BY_EMACS);

        let violations = TableFormat::default().check(&document);
        let fix_count = TableFormat::default().fix(&mut document, &NoqaMap::default());

        assert_eq!(
            (violations, fix_count, document.content()),
            (vec![], 0, TABLES_ALIGNED_BY_EMACS.to_string())
        );
    }

    #[test]
    fn fix_aligns_tables_like_emacs() {
        let mut document = doc(UNALIGNED_TABLES);

        TableFormat::default().fix(&mut document, &NoqaMap::default());

        assert_eq!(document.content(), TABLES_ALIGNED_BY_EMACS);
    }

    /// Aligned by Emacs with `org-link-descriptive`, then without it.
    const LINKS_DISPLAYED: &str = concat!(
        "| [[https://x.org][é日]] | 1 |\n",
        "|-----+---|\n",
        "| c   | 2 |\n",
    );
    const LINKS_AS_WRITTEN: &str = concat!(
        "| [[https://x.org][é日]] | 1 |\n",
        "|------------------------+---|\n",
        "| c                      | 2 |\n",
    );

    #[test]
    fn links_are_measured_as_emacs_displays_them() {
        let results = [true, false].map(|has_descriptive_links| {
            let rule = TableFormat {
                has_descriptive_links,
            };
            let mut document = doc("| [[https://x.org][é日]] | 1 |\n|-\n| c | 2 |\n");
            rule.fix(&mut document, &NoqaMap::default());
            (document.content(), rule.check(&document))
        });

        let expected = [LINKS_DISPLAYED, LINKS_AS_WRITTEN];
        assert_eq!(
            results,
            expected.map(|content| (content.to_string(), vec![]))
        );
    }

    #[test]
    fn displayed_cell_widths_match_emacs() {
        // Expected widths given by Emacs: `org-table-align`.
        let cases = [
            ("| =[[https://x.org][x]]= |", vec![22]),
            ("| ~a [[u][b]]~, x |", vec![15]),
            ("| [[u][b =c]] d= |", vec![9]),
            ("| =a [[u][b= c]] |", vec![12]),
            ("| =a ~b= [[u][b]]~ |", vec![16]),
            ("| x=[[u][b]]= |", vec![4]),
            // A link spans cells, verbatim text does not.
            ("| [[aaaa][b | c]] |", vec![1, 1]),
            ("| =a | [[u][bbb]] | c= |", vec![2, 3, 2]),
        ];
        let parser = TableFormat::default().cell_parser();

        let widths = cases.clone().map(|(row, _)| {
            parser
                .parse(row)
                .iter()
                .map(Cell::content_width)
                .collect::<Vec<_>>()
        });

        assert_eq!(widths, cases.map(|(_, expected)| expected));
    }

    #[test]
    fn numbers_are_recognized_like_emacs() {
        // Expected values given by Emacs: `org-table-number-regexp`.
        let cells = [
            "1,000", "12%", "-", "1e5", "0x1F", "nan", "NaN", "inf", "-inf", "Inf", "1/2", "(12)",
            "12 kg", "3:45", "<5", "1.2.3", "+.5", "^2", "2^", "x2", "12)", "1.5x", "16#ff", "$12",
            "12€", "1d", "e5", ".", "u-inf", "uinf",
        ];
        let expected = [
            false, true, false, true, true, true, true, true, true, true, false, false, false,
            true, true, true, true, true, true, false, true, true, true, false, false, true, false,
            false, false, true,
        ];
        assert_eq!(cells.map(is_number), expected);
    }

    #[test]
    fn canonical_no_violations() {
        let document = doc("| foo | bar |\n|-----+-----|\n| baz | qux |\n");
        assert_eq!(TableFormat::default().check(&document), vec![]);
        let mut document = document;
        assert_eq!(
            TableFormat::default().fix(&mut document, &NoqaMap::default()),
            0
        );
    }

    #[test]
    fn missing_left_space() {
        let document = doc("|foo | bar |\n");
        assert_eq!(
            TableFormat::default().check(&document),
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
            TableFormat::default().check(&document),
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
        assert_eq!(TableFormat::default().check(&document), expected);
    }

    #[test]
    fn fix_normalizes_padding() {
        let mut document = doc("|foo|bar|\n");
        let count = TableFormat::default().fix(&mut document, &NoqaMap::default());
        assert_eq!(
            (count, document.lines),
            (1, vec!["| foo | bar |".to_string()])
        );
    }

    #[test]
    fn fix_normalizes_widths() {
        let mut document = doc("| Name | Value |\n| x | 123456 |\n");
        TableFormat::default().fix(&mut document, &NoqaMap::default());
        assert_eq!(
            document.lines,
            vec!["| Name |  Value |", "| x    | 123456 |"]
        );
    }

    #[test]
    fn fix_normalizes_separator() {
        let mut document = doc("| foo | bar |\n|--+--|\n| baz | qux |\n");
        TableFormat::default().fix(&mut document, &NoqaMap::default());
        assert_eq!(
            document.lines,
            vec!["| foo | bar |", "|-----+-----|", "| baz | qux |"]
        );
    }

    #[test]
    fn multi_table_file() {
        let mut document = doc("| a | b |\n| c | d |\n\n| x | y |\n| z | w |\n");
        let count = TableFormat::default().fix(&mut document, &NoqaMap::default());
        assert_eq!(count, 0); // already canonical
        let document2 = doc("|a|b|\n|c|d|\n\nnot a table\n|x|y|\n");
        let expected = vec![
            Violation::new("ORG012", 1, "Column 1 cell missing surrounding spaces"),
            Violation::new("ORG012", 2, "Column 1 cell missing surrounding spaces"),
            Violation::new("ORG012", 5, "Column 1 cell missing surrounding spaces"),
        ];
        assert_eq!(TableFormat::default().check(&document2), expected);
    }

    #[test]
    fn empty_cell_handling() {
        let mut document = doc("| foo |  |\n| bar | baz |\n");
        TableFormat::default().fix(&mut document, &NoqaMap::default());
        assert_eq!(document.lines, vec!["| foo |     |", "| bar | baz |"]);
    }

    #[test]
    fn single_column_no_plus() {
        let mut document = doc("| only column |\n|---|\n| data |\n");
        TableFormat::default().fix(&mut document, &NoqaMap::default());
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

        let violations = TableFormat::default().check(&document);
        let fix_count = TableFormat::default().fix(&mut document, &NoqaMap::default());

        assert_eq!(
            (violations, fix_count, document.content()),
            (vec![], 0, content.to_string())
        );
    }

    #[test]
    fn fix_returns_line_count() {
        let mut document = doc("|a|\n|b|\n|c|\n");
        let count = TableFormat::default().fix(&mut document, &NoqaMap::default());
        assert_eq!(count, 3);
    }

    #[test]
    fn non_table_ignored() {
        let document = doc("* Heading\n\nSome text here.\n\n** Subsection\n");
        assert_eq!(TableFormat::default().check(&document), vec![]);
        let mut document = document;
        assert_eq!(
            TableFormat::default().fix(&mut document, &NoqaMap::default()),
            0
        );
    }

    #[test]
    fn ignores_pipes_in_src_block() {
        let content = "#+BEGIN_SRC sh\n|cat file|\n#+END_SRC\n";
        let mut document = doc(content);

        assert_eq!(TableFormat::default().check(&document), vec![]);
        assert_eq!(
            TableFormat::default().fix(&mut document, &NoqaMap::default()),
            0
        );
    }

    #[test]
    fn accented_table_fix_is_idempotent() {
        let mut document = doc("| é | ab |\n| x | y |\n");

        TableFormat::default().fix(&mut document, &NoqaMap::default());

        assert_eq!(document.lines, vec!["| é | ab |", "| x | y  |"]);
        assert_eq!(TableFormat::default().check(&document), vec![]);
    }

    #[test]
    fn wide_characters_use_two_columns() {
        let mut document = doc("| 日本 | b |\n| x | y |\n");

        TableFormat::default().fix(&mut document, &NoqaMap::default());

        assert_eq!(document.lines, vec!["| 日本 | b |", "| x    | y |"]);
        assert_eq!(TableFormat::default().check(&document), vec![]);
    }

    #[test]
    fn aligned_accented_table_is_clean() {
        let document = doc("| café | b |\n|------+---|\n| x    | y |\n");
        assert_eq!(TableFormat::default().check(&document), vec![]);
    }

    #[test]
    fn fix_keeps_table_indentation() {
        let mut document = doc("- item\n  | a | b |\n  | cc | d |\n");

        TableFormat::default().fix(&mut document, &NoqaMap::default());

        assert_eq!(
            document.lines,
            vec!["- item", "  | a  | b |", "  | cc | d |"]
        );
        assert_eq!(TableFormat::default().check(&document), vec![]);
    }

    #[test]
    fn fix_aligns_rows_on_first_row_indentation() {
        let mut document = doc("  | a | b |\n  |---+---|\n| c | d |\n");

        TableFormat::default().fix(&mut document, &NoqaMap::default());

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
        assert_eq!(TableFormat::default().check(&document), expected);
    }
}
