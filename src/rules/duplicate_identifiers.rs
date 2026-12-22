use std::collections::HashMap;

use super::Rule;
use crate::{
    document::Document,
    line_kind::{property_drawers, property_key, property_value_start},
    violation::Violation,
};

/// Properties that links lead to: `[[id:...]]` and `[[#...]]`.
const IDENTIFIER_KEYS: [&str; 2] = ["ID", "CUSTOM_ID"];

/// ORG020 – An identifier must name a single heading of the file.
///
/// Copying a subtree copies its identifiers: links then lead to the first
/// heading that has them, whichever was meant.
pub struct DuplicateIdentifiers;

/// The identifier that a line of a property drawer sets, as its key and value.
fn identifier(line: &str, value_start: usize) -> Option<(&'static str, &str)> {
    let line_key = property_key(line)?;
    let key = IDENTIFIER_KEYS
        .into_iter()
        .find(|key| key.eq_ignore_ascii_case(line_key))?;
    let value = line[value_start..].trim_end();
    (!value.is_empty()).then_some((key, value))
}

impl Rule for DuplicateIdentifiers {
    fn id(&self) -> &str {
        "ORG020"
    }
    fn description(&self) -> &str {
        "Each ID and CUSTOM_ID must be set only once in a file"
    }

    fn check(&self, doc: &Document) -> Vec<Violation> {
        let kinds = doc.line_kinds();
        let mut first_line_nos: HashMap<(&str, String), usize> = HashMap::new();
        let mut violations = Vec::new();

        // Org finds no identifier in the other drawers: ORG017 reports them.
        for line_idx in property_drawers(&kinds).into_iter().flatten() {
            let line = &doc.lines[line_idx];
            let Some((key, value)) = property_value_start(line, kinds[line_idx])
                .and_then(|value_start| identifier(line, value_start))
            else {
                continue;
            };

            // Org ignores case when it follows a link (`org-find-property`).
            let first_line_no = *first_line_nos
                .entry((key, value.to_lowercase()))
                .or_insert(line_idx + 1);
            if first_line_no != line_idx + 1 {
                let message = format!("Duplicate {key}: {value} (first on line {first_line_no})");
                violations.push(Violation::new(self.id(), line_idx + 1, message));
            }
        }

        violations
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn violations(src: &str) -> Vec<Violation> {
        DuplicateIdentifiers.check(&Document::from_content(src))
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
