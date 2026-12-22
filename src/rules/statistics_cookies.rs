use std::ops::Range;

use super::{FixStage, Fixable, Rule};
use crate::{
    document::Document,
    noqa::NoqaMap,
    statistics::{cookie_ranges, expected_progress},
    violation::Violation,
};

/// ORG024 – Statistics cookies must be up to date.
///
/// Emacs updates them when it changes a task or a checkbox, not when the text
/// is edited by hand or by another tool.
pub struct StatisticsCookies;

/// Cookie that does not show what it should.
struct StaleCookie {
    line_idx: usize,
    range: Range<usize>,
    expected: String,
}

fn stale_cookies(doc: &Document) -> Vec<StaleCookie> {
    expected_progress(&doc.lines, &doc.line_kinds())
        .into_iter()
        .enumerate()
        .filter_map(|(line_idx, progress)| Some((line_idx, progress?)))
        .flat_map(|(line_idx, progress)| {
            let line = &doc.lines[line_idx];
            cookie_ranges(line).into_iter().filter_map(move |range| {
                let expected = progress.to_cookie(&line[range.clone()]);
                (line[range.clone()] != expected).then_some(StaleCookie {
                    line_idx,
                    range,
                    expected,
                })
            })
        })
        .collect()
}

impl Rule for StatisticsCookies {
    fn id(&self) -> &str {
        "ORG024"
    }
    fn description(&self) -> &str {
        "Statistics cookies must match the tasks or checkboxes they count"
    }

    fn check(&self, doc: &Document) -> Vec<Violation> {
        stale_cookies(doc)
            .into_iter()
            .map(|cookie| {
                let found = &doc.lines[cookie.line_idx][cookie.range];
                let message = format!("Stale cookie: {found} should be {}", cookie.expected);
                Violation::new(self.id(), cookie.line_idx + 1, message)
            })
            .collect()
    }

    fn as_fixable(&self) -> Option<&dyn Fixable> {
        Some(self)
    }
}

impl Fixable for StatisticsCookies {
    fn stage(&self) -> FixStage {
        FixStage::Content
    }

    fn fix(&self, doc: &mut Document, noqa: &NoqaMap) -> usize {
        let mut count = 0;

        // From the end, so that the ranges still to process stay valid.
        for cookie in stale_cookies(doc).into_iter().rev() {
            if noqa.is_disabled(self.id(), Some(cookie.line_idx + 1)) {
                continue;
            }

            doc.lines[cookie.line_idx].replace_range(cookie.range, &cookie.expected);
            count += 1;
        }

        count
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixed(content: &str) -> (usize, String) {
        let mut document = Document::from_content(content);
        let noqa = NoqaMap::from_lines(&document.lines);
        let count = StatisticsCookies.fix(&mut document, &noqa);
        (count, document.content())
    }

    /// Check that `--fix` leaves the document as Emacs does.
    fn assert_fixed(cases: &[(&str, &str)]) {
        let found: Vec<String> = cases.iter().map(|(content, _)| fixed(content).1).collect();
        let expected: Vec<&str> = cases.iter().map(|(_, expected)| *expected).collect();
        assert_eq!(found, expected);
    }

    #[test]
    fn checkboxes_are_counted_like_emacs_does() {
        assert_fixed(&[
            (
                "* A [/] [%]\n- [X] a [9/9]\n  - [ ] b\n  - [x] c\n- [-] d\n- e\n\ntext\n\n1. [@5] [X] f\n",
                "* A [2/3] [66%]\n- [X] a [0/2]\n  - [ ] b\n  - [x] c\n- [-] d\n- e\n\ntext\n\n1. [@5] [X] f\n",
            ),
            (
                "* A [/]\n:PROPERTIES:\n:COOKIE_DATA: checkbox recursive\n:END:\n- [X] a [/]\n  - [ ] b\n    - [X] c\n** TODO B [/]\n- [ ] d\n  - [X] e\n",
                "* A [2/3]\n:PROPERTIES:\n:COOKIE_DATA: checkbox recursive\n:END:\n- [X] a [1/2]\n  - [ ] b\n    - [X] c\n** TODO B [0/1]\n- [ ] d\n  - [X] e\n",
            ),
            (
                "* A [/]\n#+begin_quote\n- [X] b\n#+end_quote\n#+begin_src org\n- [X] c\n#+end_src\n",
                "* A [1/1]\n#+begin_quote\n- [X] b\n#+end_quote\n#+begin_src org\n- [X] c\n#+end_src\n",
            ),
        ]);
    }

    #[test]
    fn tasks_are_counted_like_emacs_does() {
        assert_fixed(&[
            (
                "* A [/]\n** TODO a\n** DONE b\n** c\n*** TODO d\n",
                "* A [1/2]\n** TODO a\n** DONE b\n** c\n*** TODO d\n",
            ),
            (
                "* A [/]\n:PROPERTIES:\n:COOKIE_DATA: todo recursive\n:END:\n- [ ] x\n** B [%]\n*** TODO C\n**** DONE d\n",
                "* A [1/2]\n:PROPERTIES:\n:COOKIE_DATA: todo recursive\n:END:\n- [ ] x\n** B [50%]\n*** TODO C\n**** DONE d\n",
            ),
            (
                "#+TODO: NEXT WAIT | DONE FAIT\n* A [/]\n** NEXT a\n** FAIT b\n** TODO c\n",
                "#+TODO: NEXT WAIT | DONE FAIT\n* A [1/2]\n** NEXT a\n** FAIT b\n** TODO c\n",
            ),
        ]);
    }

    #[test]
    fn uncertain_counts_are_left_alone() {
        let contents = [
            // Nothing to count: a part number.
            "* Part [1/2]\ntext\n",
            // Tasks and checkboxes.
            "* A [9/9]\n- [X] a\n** TODO b\n",
            // A keyword that only the configuration of Emacs knows.
            "* A [9/9]\n** NEXT a\n** DONE b\n",
            // Children of two levels.
            "* A [9/9]\n*** TODO a\n** DONE b\n",
            // Not cookies, or not where they count.
            "* A =[9/9]= [[a][9/9]] [a/b]\n- [X] a\n  text [9/9]\n",
        ];

        let expected = contents.map(|content| (0, content.to_string()));
        assert_eq!(contents.map(fixed), expected);
    }

    #[test]
    fn stale_cookies_are_reported() {
        let content = "* A [1/3] [66%]\n- [X] a\n- [X] b\n- [ ] c\n";

        let expected = Violation::new("ORG024", 1, "Stale cookie: [1/3] should be [2/3]");
        assert_eq!(
            StatisticsCookies.check(&Document::from_content(content)),
            vec![expected]
        );
    }

    #[test]
    fn fix_respects_noqa() {
        let content = "# noqa-next-line: ORG024\n* A [1/3]\n- [X] a\n";
        assert_eq!(fixed(content), (0, content.to_string()));
    }
}
