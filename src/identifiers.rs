//! `:ID:` and `:CUSTOM_ID:` properties, which links lead to: `[[id:...]]` and
//! `[[#...]]`.

use crate::line_kind::{property_drawers, property_key, property_value_start, LineKind};

/// Property whose value names a heading or a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IdentifierKey {
    /// Unique among all the files that Emacs knows.
    Id,
    /// Only known in its file.
    CustomId,
}

impl IdentifierKey {
    const ALL: [Self; 2] = [Self::Id, Self::CustomId];

    pub fn name(self) -> &'static str {
        match self {
            Self::Id => "ID",
            Self::CustomId => "CUSTOM_ID",
        }
    }
}

/// Identifier set by a line of a property drawer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Identifier<'line> {
    pub line_idx: usize,
    pub key: IdentifierKey,
    pub value: &'line str,
}

/// The identifiers of a document, from top to bottom. Org finds none in the
/// drawers that are not at the place of a property drawer.
///
/// ```
/// # use org_linter::document::Document;
/// use org_linter::identifiers::{find_identifiers, Identifier, IdentifierKey};
///
/// let document = Document::from_content("* H\n:PROPERTIES:\n:ID: 6f1c\n:END:\n");
///
/// let expected = Identifier { line_idx: 2, key: IdentifierKey::Id, value: "6f1c" };
/// assert_eq!(find_identifiers(&document.lines, &document.line_kinds()), [expected]);
/// ```
pub fn find_identifiers<'line>(
    lines: &'line [String],
    kinds: &[LineKind],
) -> Vec<Identifier<'line>> {
    property_drawers(kinds)
        .into_iter()
        .flatten()
        .filter_map(|line_idx| {
            let line = &lines[line_idx];
            let line_key = property_key(line)?;
            let key = IdentifierKey::ALL
                .into_iter()
                .find(|key| key.name().eq_ignore_ascii_case(line_key))?;
            let value = line[property_value_start(line, kinds[line_idx])?..].trim_end();
            (!value.is_empty()).then_some(Identifier {
                line_idx,
                key,
                value,
            })
        })
        .collect()
}
