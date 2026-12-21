use std::fmt;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

/// A path the walk could not look into: the `.org` files behind it are
/// missing from the run.
#[derive(Debug)]
pub struct WalkError {
    walked_path: PathBuf,
    cause: walkdir::Error,
}

impl fmt::Display for WalkError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The path first, as in the other messages of the command, rather
        // than walkdir's "IO error for operation on <path>: <cause>".
        match (self.cause.path(), self.cause.io_error()) {
            (Some(path), Some(io_error)) => write!(formatter, "{}: {io_error}", path.display()),
            // walkdir loses the path of a link to a directory it cannot
            // open: the walked path at least tells where to look.
            _ => write!(
                formatter,
                "{}: error while walking the directory: {}",
                self.walked_path.display(),
                self.cause
            ),
        }
    }
}

impl std::error::Error for WalkError {}

/// Collect all `.org` files under `path` (or just `path` itself if it's a
/// file), with the entries that could not be looked into.
pub fn collect_org_files(path: &Path) -> Vec<Result<PathBuf, WalkError>> {
    if path.is_file() {
        if is_org(path) {
            return vec![Ok(path.to_path_buf())];
        }
        return vec![];
    }

    WalkDir::new(path)
        .follow_links(true)
        .into_iter()
        .filter_map(|found| match found {
            Ok(entry) => is_org_file(&entry).then(|| Ok(entry.into_path())),
            Err(cause) => can_hide_org_files(&cause).then(|| {
                Err(WalkError {
                    walked_path: path.to_path_buf(),
                    cause,
                })
            }),
        })
        .collect()
}

fn is_org_file(entry: &walkdir::DirEntry) -> bool {
    entry.file_type().is_file() && is_org(entry.path())
}

/// Whether an entry the walk could not look into may hold `.org` files. A
/// link back to a directory being walked hides nothing, nor does a link to
/// nothing, unless the link itself is named like an `.org` file.
fn can_hide_org_files(error: &walkdir::Error) -> bool {
    let is_loop = error.loop_ancestor().is_some();
    let is_target_missing = error
        .io_error()
        .is_some_and(|io_error| io_error.kind() == ErrorKind::NotFound);
    let is_named_org = error.path().is_some_and(is_org);
    !is_loop && (!is_target_missing || is_named_org)
}

fn is_org(path: &Path) -> bool {
    path.extension().and_then(|ext| ext.to_str()) == Some("org")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    /// The files found under `path`, and the errors met on the way.
    fn walk(path: &Path) -> (Vec<PathBuf>, Vec<String>) {
        let mut files = Vec::new();
        let mut errors = Vec::new();
        for found in collect_org_files(path) {
            match found {
                Ok(file_path) => files.push(file_path),
                Err(walk_error) => errors.push(walk_error.to_string()),
            }
        }
        (files, errors)
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_directory_is_reported() {
        use std::os::unix::fs::PermissionsExt;

        let dir = TempDir::new().unwrap();
        fs::write(dir.path().join("notes.org"), "* H\n").unwrap();
        let private_dir = dir.path().join("private");
        fs::create_dir(&private_dir).unwrap();
        fs::write(private_dir.join("hidden.org"), "* H\n").unwrap();
        fs::set_permissions(&private_dir, fs::Permissions::from_mode(0o000)).unwrap();

        let result = walk(dir.path());
        // Before asserting, so that the temporary directory can be removed.
        fs::set_permissions(&private_dir, fs::Permissions::from_mode(0o755)).unwrap();

        let expected_error = format!("{}: Permission denied (os error 13)", private_dir.display());
        assert_eq!(
            result,
            (vec![dir.path().join("notes.org")], vec![expected_error])
        );
    }

    #[cfg(unix)]
    #[test]
    fn link_to_unreadable_directory_is_reported() {
        use std::os::unix::fs::PermissionsExt;

        let dir = TempDir::new().unwrap();
        let private_dir = dir.path().join("private");
        fs::create_dir(&private_dir).unwrap();
        let walked_dir = dir.path().join("notes");
        fs::create_dir(&walked_dir).unwrap();
        std::os::unix::fs::symlink(&private_dir, walked_dir.join("private")).unwrap();
        fs::set_permissions(&private_dir, fs::Permissions::from_mode(0o000)).unwrap();

        let result = walk(&walked_dir);
        // Before asserting, so that the temporary directory can be removed.
        fs::set_permissions(&private_dir, fs::Permissions::from_mode(0o755)).unwrap();

        let expected_error = format!(
            "{}: error while walking the directory: Permission denied (os error 13)",
            walked_dir.display()
        );
        assert_eq!(result, (vec![], vec![expected_error]));
    }

    #[cfg(unix)]
    #[test]
    fn link_to_missing_org_file_is_reported() {
        let dir = TempDir::new().unwrap();
        let link_path = dir.path().join("moved.org");
        std::os::unix::fs::symlink(dir.path().join("nowhere.org"), &link_path).unwrap();

        let expected_error = format!(
            "{}: No such file or directory (os error 2)",
            link_path.display()
        );
        assert_eq!(walk(dir.path()), (vec![], vec![expected_error]));
    }

    #[cfg(unix)]
    #[test]
    fn links_hiding_no_org_file_are_not_errors() {
        let dir = TempDir::new().unwrap();
        fs::write(dir.path().join("notes.org"), "* H\n").unwrap();
        std::os::unix::fs::symlink(dir.path().join("nowhere.md"), dir.path().join("README.md"))
            .unwrap();
        std::os::unix::fs::symlink(dir.path(), dir.path().join("loop")).unwrap();

        assert_eq!(
            walk(dir.path()),
            (vec![dir.path().join("notes.org")], vec![])
        );
    }

    #[test]
    fn single_file() {
        let dir = TempDir::new().unwrap();
        let file_path = dir.path().join("notes.org");
        fs::write(&file_path, "* test\n").unwrap();
        assert_eq!(walk(&file_path), (vec![file_path], vec![]));
    }

    #[test]
    fn ignores_non_org_files() {
        let dir = TempDir::new().unwrap();
        fs::write(dir.path().join("notes.md"), "# md").unwrap();
        fs::write(dir.path().join("notes.org"), "* org").unwrap();
        assert_eq!(
            walk(dir.path()),
            (vec![dir.path().join("notes.org")], vec![])
        );
    }

    #[test]
    fn walks_subdirectories() {
        let dir = TempDir::new().unwrap();
        let sub = dir.path().join("sub");
        fs::create_dir(&sub).unwrap();
        fs::write(sub.join("deep.org"), "* H\n").unwrap();
        assert_eq!(walk(dir.path()), (vec![sub.join("deep.org")], vec![]));
    }
}
