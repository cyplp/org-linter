//! Adapter telling ORG020 and ORG031 which files set which `:ID:`.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::document::Document;
use crate::identifiers::{find_identifiers, IdentifierKey};
use crate::rules::{IdentifierIndex, IdentifierLocation};
use crate::walker::file_identity;

/// A note that may hold the target of a link, and that cannot be read.
#[derive(Debug)]
pub struct UnreadableNoteError {
    path: PathBuf,
    cause: io::Error,
}

impl fmt::Display for UnreadableNoteError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: {}", self.path.display(), self.cause)
    }
}

impl std::error::Error for UnreadableNoteError {}

/// Where a file sets an ID, and which file it is, whatever the path to it.
struct IndexedLocation {
    file_identity: PathBuf,
    location: IdentifierLocation,
}

/// The `:ID:` of every file of a run, read before the rules check any of them.
/// The default knows none.
#[derive(Default)]
pub struct NoteIndex {
    /// Case matters from one file to another: Emacs does not find there `abc`
    /// when a link says `ABC`.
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

    /// Tell that `all_notes` are all those that a link may lead to, even those
    /// that are not linted. When one of them cannot be read, the index stays
    /// as it was: nothing says that a link is broken.
    pub fn complete_with(&mut self, all_notes: &[PathBuf]) -> Result<(), UnreadableNoteError> {
        for path in all_notes {
            let ids = ids_of_file(path).map_err(|cause| UnreadableNoteError {
                path: path.clone(),
                cause,
            })?;
            self.known_ids.extend(ids.into_iter().map(|(id, _)| id));
        }

        self.is_complete = true;
        Ok(())
    }

    /// What this index tells to the rules that check the file at `path`.
    pub fn for_document(self: &Arc<Self>, path: &Path) -> DocumentNoteIndex {
        DocumentNoteIndex {
            index: Arc::clone(self),
            file_identity: file_identity(path),
        }
    }
}

/// The IDs that a file sets, with their line.
fn ids_of_file(path: &Path) -> io::Result<Vec<(String, usize)>> {
    let content = fs::read_to_string(path)?;
    // Telling what each line is takes much longer than this search, and many
    // files have no ID.
    if !content.to_ascii_lowercase().contains(":id:") {
        return Ok(vec![]);
    }

    let document = Document::from_content(&content);
    let ids = find_identifiers(&document.lines, &document.line_kinds())
        .into_iter()
        .filter(|identifier| identifier.key == IdentifierKey::Id)
        .map(|identifier| (identifier.value.to_string(), identifier.line_idx + 1))
        .collect();
    Ok(ids)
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
            vec![],
            vec![excluded_path.clone()],
            vec![excluded_path, missing_path],
        ]
        .map(|all_notes| {
            let mut index = NoteIndex::of_files(&files);
            let is_completed = !all_notes.is_empty() && index.complete_with(&all_notes).is_ok();
            let document_index = Arc::new(index).for_document(&linted_path);
            let can_have_targets = ["Abc", "2", "abc"].map(|id| document_index.can_have_target(id));
            (is_completed, can_have_targets)
        });

        assert_eq!(
            answers,
            [
                (false, [true; 3]),
                (true, [true, true, false]),
                (false, [true; 3])
            ]
        );
    }

    #[test]
    fn only_ids_are_indexed_whatever_their_case() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("a.org");
        fs::write(
            &path,
            "* H\n:properties:\n:id: 1\n:end:\n* I\n:PROPERTIES:\n:CUSTOM_ID: 2\n:END:\n",
        )
        .unwrap();
        let mut index = NoteIndex::of_files(std::slice::from_ref(&path));
        index.complete_with(&[path]).unwrap();

        let document_index = Arc::new(index).for_document(&dir.path().join("b.org"));
        let answers = ["1", "2"].map(|id| {
            (
                document_index.location_in_previous_file(id).is_some(),
                document_index.can_have_target(id),
            )
        });

        assert_eq!(answers, [(true, true), (false, false)]);
    }
}
