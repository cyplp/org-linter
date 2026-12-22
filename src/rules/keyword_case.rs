use std::ops::Range;

use serde::Deserialize;

use super::{FixStage, Fixable, Rule};
use crate::{document::Document, line_kind::LineKind, noqa::NoqaMap, violation::Violation};

const KEYWORD_PREFIX: &str = "#+";

/// Blocks that Org knows. The name of any other is data: `#+BEGIN_Theorem`
/// exports as the LaTeX environment `Theorem`, which is not `theorem`.
const ORG_BLOCKS: [&str; 7] = [
    "SRC", "EXAMPLE", "EXPORT", "COMMENT", "VERSE", "QUOTE", "CENTER",
];

/// Keywords that may hold a value in brackets, as `#+CAPTION[short]: long`.
/// Written so, others may be text, whose case is not to change.
const BRACKET_KEYWORDS: [&str; 2] = ["CAPTION", "RESULTS"];

/// How keywords are written. Org reads both the same way.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum KeywordCase {
    /// As Org writes the blocks it inserts (`org-insert-structure-template`).
    #[default]
    Lower,
    Upper,
}

impl KeywordCase {
    fn apply_to(self, keyword: &str) -> String {
        match self {
            Self::Lower => keyword.to_ascii_lowercase(),
            Self::Upper => keyword.to_ascii_uppercase(),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Lower => "lowercase",
            Self::Upper => "uppercase",
        }
    }
}

/// ORG028 – Keywords must all be written in the same case.
#[derive(Default)]
pub struct KeywordCaseRule {
    pub case: KeywordCase,
}

/// Where the keyword of a `#+KEYWORD:`, `#+BEGIN_X` or `#+END_X` line is,
/// without what its case may change the meaning of.
fn keyword_range(line: &str) -> Option<Range<usize>> {
    let start = line.len() - line.trim_start().len() + KEYWORD_PREFIX.len();
    let after_prefix = line.trim_start().strip_prefix(KEYWORD_PREFIX)?;
    let word_length = after_prefix.find([' ', '\t']).unwrap_or(after_prefix.len());

    // Before looking for a keyword: any character may be in the name of a
    // block, even the colon of `#+BEGIN_Note:`.
    let word = &after_prefix[..word_length];
    if let Some(block_name) = block_name(word) {
        let is_org_block = ORG_BLOCKS
            .iter()
            .any(|org_block| org_block.eq_ignore_ascii_case(block_name));
        let kept_length = if is_org_block { 0 } else { block_name.len() };
        return Some(start..start + word.len() - kept_length);
    }

    let length = after_prefix
        .find(|ch: char| !ch.is_ascii_alphanumeric() && !matches!(ch, '-' | '_'))
        .unwrap_or(after_prefix.len());
    let (keyword, rest) = after_prefix.split_at(length);

    let can_have_brackets = BRACKET_KEYWORDS
        .iter()
        .any(|bracket_keyword| bracket_keyword.eq_ignore_ascii_case(keyword));
    let is_keyword = rest.starts_with(':')
        || (can_have_brackets && rest.starts_with('[') && rest.contains("]:"));
    (is_keyword && !keyword.is_empty()).then_some(start..start + length)
}

/// `X` in `BEGIN_X` and `END_X`.
fn block_name(keyword: &str) -> Option<&str> {
    ["BEGIN_", "END_"].iter().find_map(|prefix| {
        let (start, name) = keyword.split_at_checked(prefix.len())?;
        (start.eq_ignore_ascii_case(prefix) && !name.is_empty()).then_some(name)
    })
}

impl KeywordCaseRule {
    /// The lines to change: their index, where their keyword is, and what it
    /// should be.
    fn misspelled_keywords(&self, doc: &Document) -> Vec<(usize, Range<usize>, String)> {
        let kinds = doc.line_kinds();
        doc.lines
            .iter()
            .enumerate()
            .filter(|&(line_idx, _)| {
                matches!(
                    kinds[line_idx],
                    LineKind::Directive | LineKind::BlockBoundary
                )
            })
            .filter_map(|(line_idx, line)| {
                let range = keyword_range(line)?;
                let expected = self.case.apply_to(&line[range.clone()]);
                (line[range.clone()] != expected).then_some((line_idx, range, expected))
            })
            .collect()
    }
}

impl Rule for KeywordCaseRule {
    fn id(&self) -> &str {
        "ORG028"
    }
    fn description(&self) -> &str {
        "Keywords must all be in the same case"
    }

    fn check(&self, doc: &Document) -> Vec<Violation> {
        self.misspelled_keywords(doc)
            .into_iter()
            .map(|(line_idx, range, _)| {
                let keyword = &doc.lines[line_idx][range];
                let message = format!("Keyword not in {}: #+{keyword}", self.case.name());
                Violation::new(self.id(), line_idx + 1, message)
            })
            .collect()
    }

    fn is_enabled_by_default(&self) -> bool {
        false
    }

    fn as_fixable(&self) -> Option<&dyn Fixable> {
        Some(self)
    }
}

impl Fixable for KeywordCaseRule {
    fn stage(&self) -> FixStage {
        FixStage::Content
    }

    fn fix(&self, doc: &mut Document, noqa: &NoqaMap) -> usize {
        let mut count = 0;

        for (line_idx, range, expected) in self.misspelled_keywords(doc) {
            if noqa.is_disabled(self.id(), Some(line_idx + 1)) {
                continue;
            }

            doc.lines[line_idx].replace_range(range, &expected);
            count += 1;
        }

        count
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIXED: &str = concat!(
        "#+Title: My TITLE\n",
        "#+PROPERTY: header-args:sh :results OUTPUT\n",
        "#+begin_src sh :var A=1\n#+NAME: code\n#+END_SRC\n",
        "#+CAPTION[Short]: Long\n",
        "  #+BEGIN_Theorem\n  text\n  #+end_Theorem\n",
        "#+BEGIN: clocktable :scope FILE\n#+end:\n",
    );

    fn fixed(content: &str, case: KeywordCase) -> (usize, String) {
        let mut document = Document::from_content(content);
        let noqa = NoqaMap::from_lines(&document.lines);
        let count = KeywordCaseRule { case }.fix(&mut document, &noqa);
        (count, document.content())
    }

    #[test]
    fn fix_changes_the_keywords_only() {
        let lower = concat!(
            "#+title: My TITLE\n",
            "#+property: header-args:sh :results OUTPUT\n",
            "#+begin_src sh :var A=1\n#+NAME: code\n#+end_src\n",
            "#+caption[Short]: Long\n",
            "  #+begin_Theorem\n  text\n  #+end_Theorem\n",
            "#+begin: clocktable :scope FILE\n#+end:\n",
        );
        let upper = concat!(
            "#+TITLE: My TITLE\n",
            "#+PROPERTY: header-args:sh :results OUTPUT\n",
            "#+BEGIN_SRC sh :var A=1\n#+NAME: code\n#+END_SRC\n",
            "#+CAPTION[Short]: Long\n",
            "  #+BEGIN_Theorem\n  text\n  #+END_Theorem\n",
            "#+BEGIN: clocktable :scope FILE\n#+END:\n",
        );

        assert_eq!(
            [KeywordCase::Lower, KeywordCase::Upper].map(|case| fixed(MIXED, case)),
            [(6, lower.to_string()), (4, upper.to_string())]
        );
    }

    #[test]
    fn names_of_special_blocks_are_left_alone() {
        let content = "#+BEGIN_Theorem*\n#+END_Foo:Bar\n#+BEGIN_Théorème :a B\n#+BEGIN_SRC:\n";
        let expected = "#+begin_Theorem*\n#+end_Foo:Bar\n#+begin_Théorème :a B\n#+begin_SRC:\n";
        assert_eq!(
            fixed(content, KeywordCase::Lower),
            (4, expected.to_string())
        );
    }

    #[test]
    fn keywords_in_another_case_are_reported() {
        let content = "#+BEGIN_SRC sh\nls\n#+end_src\n#+Begin_Theorem\n#+end_Theorem\n";
        let document = Document::from_content(content);

        let reported = [KeywordCase::Lower, KeywordCase::Upper]
            .map(|case| KeywordCaseRule { case }.check(&document));

        let expected = [
            vec![
                Violation::new("ORG028", 1, "Keyword not in lowercase: #+BEGIN_SRC"),
                Violation::new("ORG028", 4, "Keyword not in lowercase: #+Begin_"),
            ],
            vec![
                Violation::new("ORG028", 3, "Keyword not in uppercase: #+end_src"),
                Violation::new("ORG028", 4, "Keyword not in uppercase: #+Begin_"),
                Violation::new("ORG028", 5, "Keyword not in uppercase: #+end_"),
            ],
        ];
        assert_eq!(reported, expected);
    }

    #[test]
    fn what_is_not_a_keyword_is_left_alone() {
        let content =
            "#+ TITLE: a\n#+TITLE b\n#+: c\n#!SHEBANG:\n# TITLE: d\n#+A.B: e\n#+NAME[a]: f\n=#+TITLE:=\n";
        assert_eq!(fixed(content, KeywordCase::Lower), (0, content.to_string()));
    }

    #[test]
    fn fix_respects_noqa() {
        let content = "# noqa-next-line: ORG028\n#+RESULTS:\n: 3\n";
        assert_eq!(fixed(content, KeywordCase::Lower), (0, content.to_string()));
    }
}
