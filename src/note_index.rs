//! Adapter telling ORG020 and ORG031 which files set which `:ID:`.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::document::Document;
use crate::identifiers::{find_identifiers, IdentifierKey};
use crate::rules::{IdentifierIndex, IdentifierLocation};
use crate::walker::file_identity;

/// Where a file sets an ID, and which file it is, whatever the path to it.
struct IndexedLocation {
    file_identity: PathBuf,
    location: IdentifierLocation,
}

/// The `:ID:` of every file of a run, read before the rules check any of them.
/// The default knows none.
#[derive(Default)]
pub struct NoteIndex {
    /// Case matters: Emacs finds `abc` when a link says `abc`, not `ABC`.
    first_locations: HashMap<String, IndexedLocation>,
    known_ids: HashSet<String>,
    /// Whether an ID that is not known is an ID that no note has.
    is_complete: bool,
}

impl NoteIndex {
    /// Index of the files to lint, in the order of the run. A file that cannot
    /// be read is skipped: linting it reports the error.
    pub fn of_files(files: &[PathBuf]) -> Self {
        let mut index = Self::default();
        for path in files {
            let file_identity = file_identity(path);
            for (id, line_no) in ids_of_file(path).unwrap_or_default() {
                index.known_ids.insert(id.clone());
                index
                    .first_locations
                    .entry(id)
                    .or_insert_with(|| IndexedLocation {
                        file_identity: file_identity.clone(),
                        location: IdentifierLocation {
                            path: path.display().to_string(),
                            line_no,
                        },
                    });
            }
        }
        index
    }

    /// The same index, told that `all_notes` are all those that a link may
    /// lead to, even those that are not linted. When one of them cannot be
    /// read, nothing says that a link is broken.
    pub fn with_all_notes(mut self, all_notes: &[PathBuf]) -> Self {
        self.is_complete = true;
        for path in all_notes {
            match ids_of_file(path) {
                Some(ids) => self.known_ids.extend(ids.into_iter().map(|(id, _)| id)),
                None => self.is_complete = false,
            }
        }
        self
    }

    /// What this index tells to the rules that check the file at `path`.
    pub fn for_document(self: &Arc<Self>, path: &Path) -> DocumentNoteIndex {
        DocumentNoteIndex {
            index: Arc::clone(self),
            file_identity: file_identity(path),
        }
    }
}

/// The IDs that a file sets, with their line. `None` if it cannot be read.
fn ids_of_file(path: &Path) -> Option<Vec<(String, usize)>> {
    let content = fs::read_to_string(path).ok()?;
    // Telling what each line is takes much longer than this search, and many
    // files have no ID.
    if !content.to_ascii_lowercase().contains(":id:") {
        return Some(vec![]);
    }

    let document = Document::from_content(&content);
    let ids = find_identifiers(&document.lines, &document.line_kinds())
        .into_iter()
        .filter(|identifier| identifier.key == IdentifierKey::Id)
        .map(|identifier| (identifier.value.to_string(), identifier.line_idx + 1))
        .collect();
    Some(ids)
}

/// The index, seen from one of the files.
pub struct DocumentNoteIndex {
    index: Arc<NoteIndex>,
    file_identity: PathBuf,
}

impl IdentifierIndex for DocumentNoteIndex {
    fn location_in_previous_file(&self, id: &str) -> Option<IdentifierLocation> {
        self.index
            .first_locations
            .get(id)
            .filter(|indexed| indexed.file_identity != self.file_identity)
            .map(|indexed| indexed.location.clone())
    }

    fn can_have_target(&self, id: &str) -> bool {
        !self.index.is_complete || self.index.known_ids.contains(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn write_note(dir: &TempDir, name: &str, id: &str) -> PathBuf {
        let path = dir.path().join(name);
        fs::write(&path, format!(":PROPERTIES:\n:ID: {id}\n:END:\n")).unwrap();
        path
    }

    #[test]
    fn a_file_does_not_repeat_itself() {
        let dir = TempDir::new().unwrap();
        let first_path = write_note(&dir, "a.org", "1");
        let second_path = write_note(&dir, "b.org", "1");
        let index = Arc::new(NoteIndex::of_files(&[
            first_path.clone(),
            second_path.clone(),
        ]));

        // The same file, by another path.
        let found = [dir.path().join(".").join("a.org"), second_path].map(|path| {
            index
                .for_document(&path)
                .location_in_previous_file("1")
                .map(|location| (location.path, location.line_no))
        });

        assert_eq!(found, [None, Some((first_path.display().to_string(), 2))]);
    }

    #[test]
    fn unknown_ids_have_no_target_once_all_notes_are_read() {
        let dir = TempDir::new().unwrap();
        let linted_path = write_note(&dir, "a.org", "Abc");
        let excluded_path = write_note(&dir, "b.org", "2");
        let missing_path = dir.path().join("missing.org");
        let files = [linted_path.clone()];

        let answers = [
            NoteIndex::of_files(&files),
            NoteIndex::of_files(&files).with_all_notes(&[excluded_path]),
            NoteIndex::of_files(&files).with_all_notes(&[missing_path]),
        ]
        .map(|index| {
            let document_index = Arc::new(index).for_document(&linted_path);
            ["Abc", "2", "abc"].map(|id| document_index.can_have_target(id))
        });

        assert_eq!(answers, [[true; 3], [true, true, false], [true; 3]]);
    }
}
