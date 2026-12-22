use unicode_width::UnicodeWidthChar;

use super::{FixStage, Fixable, Rule};
use crate::{
    document::Document,
    line_kind::{heading_level, property_value_start, LineKind},
    noqa::NoqaMap,
    violation::Violation,
};

/// Org mode forces `tab-width` to 8 in its buffers.
pub const DEFAULT_TAB_WIDTH: usize = 8;

/// ORG003 – No hard tab characters.
pub struct HardTabs {
    pub tab_width: usize,
}

impl Default for HardTabs {
    fn default() -> Self {
        Self {
            tab_width: DEFAULT_TAB_WIDTH,
        }
    }
}

/// Replace each tab with the spaces reaching the next tab stop, so text
/// aligned in columns stays aligned as Emacs displayed it.
fn expand_tabs(line: &str, tab_width: usize) -> String {
    // A configured width of 0 would divide by zero: treat it as 1.
    let tab_width = tab_width.max(1);
    let mut expanded = String::with_capacity(line.len());
    let mut column = 0;
    for ch in line.chars() {
        if ch == '\t' {
            let space_count = tab_width - column % tab_width;
            expanded.push_str(&" ".repeat(space_count));
            column += space_count;
        } else {
            expanded.push(ch);
            column += ch.width().unwrap_or(0);
        }
    }
    expanded
}

/// Expand the tabs of a line, except those of a property value: Org returns
/// it as written (`org-entry-get`), so expanding them would change the data.
fn fixed_line(line: &str, kind: LineKind, tab_width: usize) -> String {
    let layout_end = property_value_start(line, kind).unwrap_or(line.len());
    let (layout, value) = line.split_at(layout_end);
    expand_tabs(layout, tab_width) + value
}

impl Rule for HardTabs {
    fn id(&self) -> &str {
        "ORG003"
    }
    fn description(&self) -> &str {
        "No hard tab characters"
    }

    fn check(&self, doc: &Document) -> Vec<Violation> {
        let line_kinds = doc.line_kinds();
        doc.lines
            .iter()
            .enumerate()
            .filter(|(line_idx, _)| !line_kinds[*line_idx].is_verbatim())
            .filter(|(_, line)| line.contains('\t'))
            .map(|(line_idx, _)| {
                Violation::new(self.id(), line_idx + 1, "Hard tab character found")
            })
            .collect()
    }

    fn as_fixable(&self) -> Option<&dyn Fixable> {
        Some(self)
    }
}

impl Fixable for HardTabs {
    fn stage(&self) -> FixStage {
        FixStage::Content
    }

    fn fix(&self, doc: &mut Document, noqa: &NoqaMap) -> usize {
        let line_kinds = doc.line_kinds();
        let mut count = 0;
        for (line_idx, line) in doc.lines.iter_mut().enumerate() {
            let is_fixable = !line_kinds[line_idx].is_verbatim()
                && !noqa.is_disabled(self.id(), Some(line_idx + 1));
            if !is_fixable {
                continue;
            }

            let fixed = fixed_line(line, line_kinds[line_idx], self.tab_width);
            // `*<TAB>text` is text for Org: only its author knows whether it
            // was meant as a heading.
            let creates_heading = heading_level(line).is_none() && heading_level(&fixed).is_some();
            if fixed != *line && !creates_heading {
                *line = fixed;
                count += 1;
            }
        }
        count
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Document;

    #[test]
    fn detects_tab() {
        let document = Document::from_content("* H\n\tcontent\n");
        let expected = vec![Violation::new("ORG003", 2, "Hard tab character found")];
        assert_eq!(HardTabs::default().check(&document), expected);
    }

    fn expanded(src: &str, tab_width: usize) -> Vec<String> {
        let mut document = Document::from_content(src);
        HardTabs { tab_width }.fix(&mut document, &NoqaMap::default());
        document.lines
    }

    #[test]
    fn fix_expands_to_next_tab_stop() {
        assert_eq!(
            expanded("\tindented\na\tb\nabcdefgh\tc\n", 8),
            vec!["        indented", "a       b", "abcdefgh        c"]
        );
    }

    #[test]
    fn fix_keeps_columns_aligned() {
        assert_eq!(expanded("ab\t1\nabcd\t2\n", 4), vec!["ab  1", "abcd    2"]);
    }

    #[test]
    fn zero_tab_width_is_one_column() {
        assert_eq!(expanded("a\tb\n", 0), vec!["a b"]);
    }

    #[test]
    fn fix_counts_wide_characters_as_two_columns() {
        assert_eq!(expanded("日本\tx\n", 8), vec!["日本    x"]);
    }

    #[test]
    fn fix_keeps_property_values_as_written() {
        let mut document = Document::from_content(
            "* H\n:PROPERTIES:\n:NOTE:\ta\tb\n:RAW: c\td\n:EMPTY:\t\n:END:\n",
        );

        let fix_count = HardTabs::default().fix(&mut document, &NoqaMap::default());

        // The tabs left in the values are still reported: they are fixed by
        // hand, or silenced when they are meant.
        let expected_content = "* H\n:PROPERTIES:\n:NOTE:  a\tb\n:RAW: c\td\n:EMPTY: \n:END:\n";
        let expected_violations = vec![
            Violation::new("ORG003", 3, "Hard tab character found"),
            Violation::new("ORG003", 4, "Hard tab character found"),
        ];
        assert_eq!(
            (
                fix_count,
                document.content(),
                HardTabs::default().check(&document)
            ),
            (2, expected_content.to_string(), expected_violations)
        );
    }

    #[test]
    fn fix_keeps_property_keyword_values_as_written() {
        let content = "#+PROPERTY:\tNOTE\ta\tb\n#+property: RAW c\td\n#+TITLE: e\tf\n";

        let expected = vec![
            "#+PROPERTY:     NOTE    a\tb",
            "#+property: RAW c\td",
            "#+TITLE: e      f",
        ];
        assert_eq!(expanded(content, 8), expected);
    }

    #[test]
    fn fix_does_not_make_headings() {
        let content = "*\ttext\n**\t\n* Title\tend\n";
        assert_eq!(expanded(content, 8), vec!["*\ttext", "**\t", "* Title end"]);
    }

    #[test]
    fn ignores_tabs_in_src_block() {
        let content = "* H\n\n#+BEGIN_SRC makefile\nall:\n\techo hi\n#+END_SRC\n";
        let mut document = Document::from_content(content);

        assert_eq!(HardTabs::default().check(&document), vec![]);
        assert_eq!(
            HardTabs::default().fix(&mut document, &NoqaMap::default()),
            0
        );
        assert_eq!(document.content(), content);
    }
}
