use std::sync::Arc;

use super::Rule;
use crate::{
    document::Document,
    identifiers::{find_identifiers, IdentifierKey},
    inline_markup::link_paths,
    violation::Violation,
};

pub const IDENTIFIER_LINKS_ID: &str = "ORG031";

const ID_LINK_PREFIX: &str = "id:";

/// Where a file sets an ID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdentifierLocation {
    /// As shown to the user.
    pub path: String,
    pub line_no: usize,
}

/// Port through which the rules know the `:ID:` of the other files.
///
/// Rules see one document at a time: which files are read, and when, is the
/// choice of the caller.
pub trait IdentifierIndex: Send + Sync {
    /// Where the ID is set first, if it is in a file read before this one.
    /// Asking about previous files only reports a duplicate once.
    fn location_in_previous_file(&self, id: &str) -> Option<IdentifierLocation>;

    /// Whether a link to this ID may lead somewhere. Always, as long as some
    /// notes may not have been read.
    fn can_have_target(&self, id: &str) -> bool;
}

/// For a document read alone: nothing is known of the others.
pub struct UnknownIdentifiers;

impl IdentifierIndex for UnknownIdentifiers {
    fn location_in_previous_file(&self, _id: &str) -> Option<IdentifierLocation> {
        None
    }

    fn can_have_target(&self, _id: &str) -> bool {
        true
    }
}

/// ORG031 – Links to an ID must lead to a note.
///
/// Only the user knows whether the files of a run are all their notes: a link
/// may lead out of the directory being linted. Hence a rule to enable.
pub struct IdentifierLinks {
    index: Arc<dyn IdentifierIndex>,
}

impl IdentifierLinks {
    pub fn new(index: Arc<dyn IdentifierIndex>) -> Self {
        Self { index }
    }

    /// The ID that nothing sets, if the link leads to one. `own_ids` are those
    /// of the document, in lowercase.
    fn missing_id<'link>(&self, link_path: &'link str, own_ids: &[String]) -> Option<&'link str> {
        let target = link_path.strip_prefix(ID_LINK_PREFIX)?.trim();
        // What follows is to be looked for from there (`::*Title`), unless the
        // ID itself holds `::`: Emacs tries both (`org-id-open`).
        let id = target.split("::").next()?.trim();
        if id.is_empty() {
            return None;
        }

        let has_target = [id, target].iter().any(|candidate| {
            // Emacs only ignores case in the file of the link.
            own_ids.contains(&candidate.to_lowercase()) || self.index.can_have_target(candidate)
        });
        (!has_target).then_some(id)
    }
}

impl Rule for IdentifierLinks {
    fn id(&self) -> &str {
        IDENTIFIER_LINKS_ID
    }
    fn description(&self) -> &str {
        "Links to an ID must lead to a note"
    }

    fn check(&self, doc: &Document) -> Vec<Violation> {
        let kinds = doc.line_kinds();
        let own_ids: Vec<String> = find_identifiers(&doc.lines, &kinds)
            .into_iter()
            .filter(|identifier| identifier.key == IdentifierKey::Id)
            .map(|identifier| identifier.value.to_lowercase())
            .collect();

        doc.lines
            .iter()
            .enumerate()
            .filter(|&(line_idx, _)| kinds[line_idx].is_org_text())
            .flat_map(|(line_idx, line)| {
                link_paths(line)
                    .iter()
                    .filter_map(|link_path| self.missing_id(link_path, &own_ids))
                    .map(|id| {
                        let message = format!("Link to an unknown ID: {id}");
                        Violation::new(self.id(), line_idx + 1, message)
                    })
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    fn is_enabled_by_default(&self) -> bool {
        false
    }

    fn depends_on_other_files(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// All the notes are read, and no other ID is found.
    struct TwoIds;

    impl IdentifierIndex for TwoIds {
        fn location_in_previous_file(&self, _id: &str) -> Option<IdentifierLocation> {
            None
        }

        fn can_have_target(&self, id: &str) -> bool {
            ["6f1c", "a::b"].contains(&id)
        }
    }

    #[test]
    fn links_to_unknown_ids_are_reported() {
        let content = concat!(
            "* [[id:1][a]]\n",
            "[[id:6f1c]] [[id:6f1c::*Title][b]] [[id:2::*Title]]\n",
            "[[id:]] [[#3]] [[3]] =[[id:3]]=\n",
            "#+BEGIN_SRC org\n[[id:3]]\n#+END_SRC\n",
            "[[id:a::b]] [[id:6F1C]] [[id:OWN]]\n",
            "* H\n:PROPERTIES:\n:ID: Own\n:END:\n",
        );

        let expected = vec![
            Violation::new("ORG031", 1, "Link to an unknown ID: 1"),
            Violation::new("ORG031", 2, "Link to an unknown ID: 2"),
            Violation::new("ORG031", 7, "Link to an unknown ID: 6F1C"),
        ];
        assert_eq!(
            IdentifierLinks::new(Arc::new(TwoIds)).check(&Document::from_content(content)),
            expected
        );
    }
}
