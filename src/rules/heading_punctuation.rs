use super::Rule;
use crate::{
    document::Document,
    heading::{heading_title, TodoKeywords},
    noqa::without_inline_directive,
    violation::Violation,
};

/// Marks that end a sentence, or announce what follows, and their fullwidth
/// forms. A question or an exclamation may be a title.
const REPORTED_ENDINGS: [char; 8] = ['.', ',', ';', ':', '。', '，', '；', '：'];

const ELLIPSIS: &str = "...";

/// ORG030 – Headings must not end with punctuation.
///
/// A heading is not a sentence. There is no fix: a `[[*Title]]` link, maybe in
/// another file, would no longer lead to the heading.
pub struct HeadingPunctuation;

/// The punctuation mark that `title` should not end with.
fn reported_ending(title: &str) -> Option<char> {
    title
        .chars()
        .next_back()
        .filter(|last_char| REPORTED_ENDINGS.contains(last_char) && !title.ends_with(ELLIPSIS))
}

impl Rule for HeadingPunctuation {
    fn id(&self) -> &str {
        "ORG030"
    }
    fn description(&self) -> &str {
        "Headings must not end with punctuation"
    }

    fn check(&self, doc: &Document) -> Vec<Violation> {
        let kinds = doc.line_kinds();
        let keywords = TodoKeywords::of_lines(&doc.lines, &kinds);

        doc.lines
            .iter()
            .enumerate()
            .filter(|&(line_idx, _)| kinds[line_idx].heading_level().is_some())
            .filter_map(|(line_idx, line)| {
                let heading = without_inline_directive(line, kinds[line_idx]);
                let ending = reported_ending(&heading_title(heading, &keywords))?;
                let message = format!("Heading ends with punctuation: {ending}");
                Some(Violation::new(self.id(), line_idx + 1, message))
            })
            .collect()
    }

    fn is_enabled_by_default(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn violations(content: &str) -> Vec<Violation> {
        HeadingPunctuation.check(&Document::from_content(content))
    }

    #[test]
    fn headings_ending_with_punctuation_are_reported() {
        let content = concat!(
            "* Installation.\n",
            "** TODO [#A] Utilisation :  :work:\n",
            "** Shopping: [1/2]\n",
            "* 安装。\n",
            "* Usage. # noqa: ORG030\n",
        );

        let expected =
            [(1, '.'), (2, ':'), (3, ':'), (4, '。'), (5, '.')].map(|(line_no, ending)| {
                Violation::new(
                    "ORG030",
                    line_no,
                    format!("Heading ends with punctuation: {ending}"),
                )
            });
        assert_eq!(violations(content), expected);
    }

    #[test]
    fn other_endings_are_accepted() {
        let content = concat!(
            "* Installation\n* Why?\n* Done!\n* To be continued...\n* And so on…\n",
            "* Tagged :work:\n* =a.=\n* [[https://a.org][b.]]\n* TODO\n* [1/2]\n*\n",
            "Text.\n",
            "#+BEGIN_SRC org\n* Code.\n#+END_SRC\n",
        );
        assert_eq!(violations(content), vec![]);
    }
}
