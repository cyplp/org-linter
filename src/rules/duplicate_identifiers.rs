use std::collections::HashMap;
use std::sync::Arc;

use super::{IdentifierIndex, Rule};
use crate::{
    document::Document,
    identifiers::{find_identifiers, IdentifierKey},
    violation::Violation,
};

pub const DUPLICATE_IDENTIFIERS_ID: &str = "ORG020";

/// ORG020 – An identifier must name a single heading.
///
/// Copying a subtree, or a file, copies its identifiers: links then lead to the
/// first heading that has them, whichever was meant. An `ID` is looked for in
/// all the notes, a `CUSTOM_ID` only in its file.
pub struct DuplicateIdentifiers {
    index: Arc<dyn IdentifierIndex>,
}

impl DuplicateIdentifiers {
    pub fn new(index: Arc<dyn IdentifierIndex>) -> Self {
        Self { index }
    }
}

impl Rule for DuplicateIdentifiers {
    fn id(&self) -> &str {
        DUPLICATE_IDENTIFIERS_ID
    }
    fn description(&self) -> &str {
        "Each ID must be set only once, and each CUSTOM_ID once per file"
    }

    fn check(&self, doc: &Document) -> Vec<Violation> {
        let kinds = doc.line_kinds();
        let mut first_line_nos: HashMap<(IdentifierKey, String), usize> = HashMap::new();
        let mut violations = Vec::new();

        // Org finds no identifier in the other drawers: ORG017 reports them.
        for identifier in find_identifiers(&doc.lines, &kinds) {
            let line_no = identifier.line_idx + 1;
            // Org ignores case when it looks for a property in a file
            // (`org-find-property`).
            let first_line_no = *first_line_nos
                .entry((identifier.key, identifier.value.to_lowercase()))
                .or_insert(line_no);

            let first_place = if first_line_no != line_no {
                Some(format!("on line {first_line_no}"))
            } else if identifier.key == IdentifierKey::Id {
                self.index
                    .location_in_previous_file(identifier.value)
                    .map(|location| format!("in {}, line {}", location.path, location.line_no))
            } else {
                None
            };
            if let Some(first_place) = first_place {
                let message = format!(
                    "Duplicate {}: {} (first {first_place})",
                    identifier.key.name(),
                    identifier.value
                );
                violations.push(Violation::new(self.id(), line_no, message));
            }
        }

        violations
    }

    fn depends_on_other_files(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::{IdentifierLocation, UnknownIdentifiers};

    fn violations(src: &str) -> Vec<Violation> {
        DuplicateIdentifiers::new(Arc::new(UnknownIdentifiers)).check(&Document::from_content(src))
    }

    /// A heading with a property drawer of 1 line: 4 lines in all.
    fn heading_with(property: &str) -> String {
        format!("* H\n:PROPERTIES:\n{property}\n:END:\n")
    }

    #[test]
    fn repeated_identifiers_are_reported() {
        let content = [
            ":ID: 6f1c",
            ":CUSTOM_ID: Setup",
            ":ID:       6f1c",
            ":custom_id: setup ",
            ":ID: 6f1c",
        ]
        .map(heading_with)
        .concat();

        let expected = vec![
            Violation::new("ORG020", 11, "Duplicate ID: 6f1c (first on line 3)"),
            Violation::new("ORG020", 15, "Duplicate CUSTOM_ID: setup (first on line 7)"),
            Violation::new("ORG020", 19, "Duplicate ID: 6f1c (first on line 3)"),
        ];
        assert_eq!(violations(&content), expected);
    }

    /// Another file sets the ID `6f1c`, and nothing else.
    struct OtherFile;

    impl IdentifierIndex for OtherFile {
        fn location_in_previous_file(&self, id: &str) -> Option<IdentifierLocation> {
            (id == "6f1c").then(|| IdentifierLocation {
                path: "a.org".to_string(),
                line_no: 7,
            })
        }

        fn can_have_target(&self, _id: &str) -> bool {
            true
        }
    }

    #[test]
    fn ids_of_the_other_files_count() {
        let content = [":ID: 6f1c", ":ID: 6f1c", ":ID: 1", ":CUSTOM_ID: 6f1c"]
            .map(heading_with)
            .concat();

        let expected = vec![
            Violation::new("ORG020", 3, "Duplicate ID: 6f1c (first in a.org, line 7)"),
            Violation::new("ORG020", 7, "Duplicate ID: 6f1c (first on line 3)"),
        ];
        assert_eq!(
            DuplicateIdentifiers::new(Arc::new(OtherFile)).check(&Document::from_content(&content)),
            expected
        );
    }

    #[test]
    fn identifier_of_the_file_counts() {
        let content = format!(":PROPERTIES:\n:ID: 1\n:END:\n{}", heading_with(":ID: 1"));

        let expected = Violation::new("ORG020", 6, "Duplicate ID: 1 (first on line 2)");
        assert_eq!(violations(&content), vec![expected]);
    }

    #[test]
    fn other_repetitions_are_accepted() {
        let content = [
            ":ID: 1",
            ":ID: 2",
            ":CUSTOM_ID: 1",
            ":ID:",
            ":ID:",
            ":CATEGORY: a",
            ":CATEGORY: a",
        ]
        .map(heading_with)
        .concat();
        // Neither is an identifier for Org.
        let ignored = "text\n:PROPERTIES:\n:ID: 1\n:END:\n\
                       #+BEGIN_EXAMPLE\n:PROPERTIES:\n:ID: 1\n:END:\n#+END_EXAMPLE\n";

        assert_eq!(violations(&(content + ignored)), vec![]);
    }
}
