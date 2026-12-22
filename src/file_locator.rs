//! Adapter telling ORG022 which files exist.

use std::env;
use std::path::{Path, PathBuf};

use crate::rules::FileLocator;

/// Looks for files on the disk, from the directory of a document.
pub struct DiskFileLocator {
    base_dir: PathBuf,
}

impl DiskFileLocator {
    /// Locator for the links of the document at `document_path`.
    pub fn for_document(document_path: &Path) -> Self {
        Self {
            base_dir: document_path
                .parent()
                .map_or_else(PathBuf::new, Path::to_path_buf),
        }
    }

    /// `None` for a path in a home directory that is not known.
    fn full_path(&self, path: &str) -> Option<PathBuf> {
        if path == "~" {
            return env::home_dir();
        }
        if let Some(path_in_home) = path.strip_prefix("~/") {
            return env::home_dir().map(|home_dir| home_dir.join(path_in_home));
        }
        // An absolute path replaces the base directory.
        (!path.starts_with('~')).then(|| self.base_dir.join(path))
    }
}

impl FileLocator for DiskFileLocator {
    fn has_file(&self, path: &str) -> bool {
        // When the disk does not answer, as in a directory that cannot be
        // read, nothing says that the file is missing.
        self.full_path(path)
            .is_none_or(|full_path| full_path.try_exists().unwrap_or(true))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    #[test]
    fn files_are_looked_for_from_the_document() {
        let dir = TempDir::new().unwrap();
        fs::create_dir(dir.path().join("notes")).unwrap();
        fs::write(dir.path().join("image.png"), "").unwrap();
        let locator = DiskFileLocator::for_document(&dir.path().join("notes/a.org"));
        let absolute_path = dir.path().join("image.png").display().to_string();

        let found = [
            "../image.png",
            "../notes",
            &absolute_path,
            "~",
            "~someone/a",
            "image.png",
            "~/no/such/file",
        ]
        .map(|path| locator.has_file(path));

        assert_eq!(found, [true, true, true, true, true, false, false]);
    }
}
