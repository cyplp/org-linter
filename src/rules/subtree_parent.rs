use super::{heading_levels, Rule};
use crate::{document::Document, violation::Violation};

/// ORG011 – A heading below level 1 must have a parent heading.
///
/// A heading is an orphan when no heading of a lower level comes before it,
/// e.g. a file starting with `**`. Level jumps under an existing parent
/// (`*` then `***`) are ORG001's: reporting them here too would report the
/// same problem twice.
pub struct SubtreeParent;

impl Rule for SubtreeParent {
    fn id(&self) -> &str {
        "ORG011"
    }
    fn description(&self) -> &str {
        "Every heading below level 1 must have a parent heading"
    }

    fn check(&self, doc: &Document) -> Vec<Violation> {
        let mut violations = Vec::new();
        let mut lowest_level_seen: Option<usize> = None;

        for (line_idx, heading) in heading_levels(doc).into_iter().enumerate() {
            let Some(level) = heading else { continue };

            let has_parent = lowest_level_seen.is_some_and(|lowest_level| lowest_level < level);
            if level > 1 && !has_parent {
                violations.push(Violation::new(
                    self.id(),
                    line_idx + 1,
                    format!(
                        "Level-{level} heading has no parent (expected a level-{} heading above)",
                        level - 1
                    ),
                ));
            }

            lowest_level_seen =
                Some(lowest_level_seen.map_or(level, |lowest_level| lowest_level.min(level)));
        }

        violations
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Document;
    use std::path::PathBuf;

    fn violations(src: &str) -> Vec<Violation> {
        SubtreeParent.check(&Document::from_content(
            PathBuf::from("test.org"),
            src.to_string(),
        ))
    }

    fn orphan(line_no: usize, level: usize) -> Violation {
        Violation::new(
            "ORG011",
            line_no,
            format!(
                "Level-{level} heading has no parent (expected a level-{} heading above)",
                level - 1
            ),
        )
    }

    #[test]
    fn valid_nested_structure() {
        assert_eq!(violations("* H1\n** H2\n*** H3\n** H2b\n* H1b\n"), vec![]);
    }

    #[test]
    fn file_starting_at_level_two() {
        assert_eq!(violations("** H2\n*** H3\n"), vec![orphan(1, 2)]);
    }

    #[test]
    fn every_orphan_is_reported() {
        assert_eq!(
            violations("** A\n*** B\n** C\n* D\n** E\n"),
            vec![orphan(1, 2), orphan(3, 2)]
        );
    }

    #[test]
    fn level_jump_under_a_parent_is_left_to_org001() {
        assert_eq!(violations("* H1\n*** H3\n*** H3b\n"), vec![]);
    }

    #[test]
    fn going_back_up_is_allowed() {
        assert_eq!(violations("* A\n** B\n*** C\n* D\n** E\n"), vec![]);
    }

    #[test]
    fn empty_file_no_violation() {
        assert_eq!(violations(""), vec![]);
    }

    #[test]
    fn single_top_level_heading_ok() {
        assert_eq!(violations("* Title\n"), vec![]);
    }

    #[test]
    fn ignores_headings_in_src_block() {
        assert_eq!(
            violations("* A\n#+BEGIN_SRC org\n*** deep\n#+END_SRC\n"),
            vec![]
        );
    }
}
