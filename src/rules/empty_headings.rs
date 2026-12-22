use super::Rule;
use crate::{
    document::Document,
    heading::{has_title, TodoKeywords},
    violation::Violation,
};

/// ORG026 – Headings must have a title.
///
/// One without title is often left over from an edit, and gives an empty entry
/// in the table of contents.
pub struct EmptyHeadings;

impl Rule for EmptyHeadings {
    fn id(&self) -> &str {
        "ORG026"
    }
    fn description(&self) -> &str {
        "Headings must have a title"
    }

    fn check(&self, doc: &Document) -> Vec<Violation> {
        let kinds = doc.line_kinds();
        let keywords = TodoKeywords::of_lines(&doc.lines, &kinds);

        doc.lines
            .iter()
            .enumerate()
            .filter(|&(line_idx, _)| kinds[line_idx].heading_level().is_some())
            .filter(|(_, line)| !has_title(line, &keywords))
            .map(|(line_idx, _)| Violation::new(self.id(), line_idx + 1, "Heading without title"))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reported_lines(content: &str) -> Vec<usize> {
        EmptyHeadings
            .check(&Document::from_content(content))
            .iter()
            .filter_map(|violation| violation.line)
            .collect()
    }

    #[test]
    fn headings_without_title_are_reported() {
        let content = "* Title\n** TODO\ntext\n** :tag:\n";

        let expected = vec![
            Violation::new("ORG026", 2, "Heading without title"),
            Violation::new("ORG026", 4, "Heading without title"),
        ];
        assert_eq!(
            EmptyHeadings.check(&Document::from_content(content)),
            expected
        );
    }

    #[test]
    fn what_is_around_a_title_is_not_one() {
        // As read by Emacs, except the last two: it takes a cookie for a title,
        // and does not read stars alone as a heading.
        let content = concat!(
            "* \n* DONE  \n* [#A]\n* TODO [#A] :a:b_c:\n* COMMENT\n* TODO COMMENT :a:\n",
            "* TODO [1/3]\n*\n",
        );
        assert_eq!(reported_lines(content), [1, 2, 3, 4, 5, 6, 7, 8]);
    }

    #[test]
    fn any_other_text_is_a_title() {
        let content = concat!(
            "* TODO TODO\n* NEXT\n* todo\n* ::\n* [#10]\n* :not a tag:\n",
            "* [[#custom-id]]\n* <2026-01-01 Thu>\n* COMMENT Title :a:\n",
            "#+BEGIN_SRC org\n* TODO\n#+END_SRC\n",
        );
        assert_eq!(reported_lines(content), [0; 0]);
    }

    #[test]
    fn todo_keywords_of_the_file_are_used() {
        let content = "#+TODO: NEXT | FAIT\n* NEXT\n* FAIT :a:\n* TODO\n";
        assert_eq!(reported_lines(content), [2, 3]);
    }
}
