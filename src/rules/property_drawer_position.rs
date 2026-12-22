use super::Rule;
use crate::{
    document::Document,
    line_kind::{file_property_drawer_place, first_foreign_line, LineKind},
    violation::Violation,
};

/// ORG017 – Property drawers must be where Org reads them, and hold only
/// properties.
///
/// Org reads any other `:PROPERTIES:` drawer as a plain one, without a
/// warning: `org-entry-get` finds no property in it, and the links to its
/// `:ID:` or `:CUSTOM_ID:` lead nowhere.
pub struct PropertyDrawerPosition;

/// Whether the line follows a heading, or its planning. Not even another
/// drawer may come in between.
fn is_right_after_heading(kinds: &[LineKind], line_idx: usize) -> bool {
    let is_heading = |idx: usize| matches!(kinds[idx], LineKind::Heading { .. });
    match line_idx.checked_sub(1) {
        // The classification only knows planning right after a heading.
        Some(previous_idx) => is_heading(previous_idx) || kinds[previous_idx] == LineKind::Planning,
        None => false,
    }
}

impl Rule for PropertyDrawerPosition {
    fn id(&self) -> &str {
        "ORG017"
    }
    fn description(&self) -> &str {
        "Property drawers must follow a heading or start the file, and hold only properties"
    }

    fn check(&self, doc: &Document) -> Vec<Violation> {
        let kinds = doc.line_kinds();
        let file_drawer_place = file_property_drawer_place(&kinds);

        kinds
            .iter()
            .enumerate()
            .filter(|(_, kind)| **kind == LineKind::PropertyDrawerStart)
            .filter_map(|(drawer_idx, _)| {
                let is_well_placed = is_right_after_heading(&kinds, drawer_idx)
                    || file_drawer_place == Some(drawer_idx);
                if !is_well_placed {
                    return Some(Violation::new(
                        self.id(),
                        drawer_idx + 1,
                        "Properties are ignored by Org unless right after a heading, \
                         its planning, or at the top of the file",
                    ));
                }

                let foreign_idx = first_foreign_line(&kinds, drawer_idx)?;
                Some(Violation::new(
                    self.id(),
                    foreign_idx + 1,
                    "Not a property: Org ignores the whole drawer",
                ))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DRAWER: &str = ":PROPERTIES:\n:ID: 1\n:END:\n";

    /// Violations as `(line, whether the drawer is misplaced)`.
    fn violations(src: &str) -> Vec<(usize, bool)> {
        PropertyDrawerPosition
            .check(&Document::from_content(src))
            .into_iter()
            .map(|violation| {
                let is_misplaced = violation.message.starts_with("Properties are ignored");
                (violation.line.unwrap(), is_misplaced)
            })
            .collect()
    }

    #[test]
    fn drawers_that_org_reads_are_accepted() {
        let contents = [
            format!("* H\n{DRAWER}"),
            format!("* H\nSCHEDULED: <2026-12-22 Tue>\n{DRAWER}"),
            format!("{DRAWER}#+title: Note\n"),
            format!("\n# comment\n{DRAWER}"),
            format!("#+BEGIN_EXAMPLE\n{DRAWER}#+END_EXAMPLE\n"),
            "* H\n:PROPERTIES:\n:END:\n".to_string(),
        ];

        let found = contents.map(|content| violations(&content));

        assert_eq!(found, [(); 6].map(|_| vec![]));
    }

    #[test]
    fn misplaced_drawers_are_reported() {
        let contents = [
            format!("* H\ntext\n{DRAWER}"),
            format!("* H\n\n{DRAWER}"),
            format!("* H\n:LOGBOOK:\n:END:\n{DRAWER}"),
            format!("* H\n{DRAWER}{DRAWER}"),
            format!("#+title: Note\n{DRAWER}"),
            format!("# comment\n\n{DRAWER}"),
        ];

        let found = contents.map(|content| violations(&content));

        assert_eq!(
            found,
            [3, 3, 4, 5, 2, 3].map(|line_no| vec![(line_no, true)])
        );
    }

    #[test]
    fn line_that_is_not_a_property_is_reported() {
        let contents = [
            "* H\n:PROPERTIES:\n:ID: 1\nnote\nother note\n:END:\n",
            "* H\n:PROPERTIES:\n\n:ID: 1\n:END:\n",
            ":PROPERTIES:\n:ID:1\n:END:\n",
        ];

        let found = contents.map(violations);

        assert_eq!(found, [4, 3, 2].map(|line_no| vec![(line_no, false)]));
    }
}
