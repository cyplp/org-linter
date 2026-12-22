use std::collections::HashSet;
use std::fmt;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

use crate::exclusion::ExcludedPaths;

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

/// Collect the files to lint, with the entries that could not be looked
/// into: every given file, whatever its name, and the `.org` files of every
/// given directory, sorted by name, except the excluded ones.
///
/// A file reached several ways is returned once, under its first path.
pub fn collect_org_files(
    paths: &[PathBuf],
    excluded: &ExcludedPaths,
) -> Vec<Result<PathBuf, WalkError>> {
    collect_files(paths, excluded, is_org)
}

/// Collect the files that a link may lead to: as `collect_org_files`, with the
/// excluded files, and the archives that Emacs writes next to them.
pub fn collect_link_targets(paths: &[PathBuf]) -> Vec<Result<PathBuf, WalkError>> {
    collect_files(paths, &ExcludedPaths::default(), |path| {
        is_org(path) || is_org_archive(path)
    })
}

fn collect_files(
    paths: &[PathBuf],
    excluded: &ExcludedPaths,
    is_wanted: fn(&Path) -> bool,
) -> Vec<Result<PathBuf, WalkError>> {
    let mut seen_files = HashSet::new();
    paths
        .iter()
        .flat_map(|path| walk(path, excluded, is_wanted))
        .filter(|found| match found {
            Ok(file_path) => seen_files.insert(file_identity(file_path)),
            Err(_) => true,
        })
        .collect()
}

/// The same for every path leading to a file: `a.org`, `./a.org`, a link.
pub(crate) fn file_identity(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn walk(
    path: &Path,
    excluded: &ExcludedPaths,
    is_wanted: fn(&Path) -> bool,
) -> Vec<Result<PathBuf, WalkError>> {
    if path.is_file() {
        return vec![Ok(path.to_path_buf())];
    }

    let exclusion = excluded.under(path);
    let is_hidden_by_exclusion = |error: &walkdir::Error| {
        error
            .path()
            .is_some_and(|error_path| exclusion.is_excluded(error_path))
    };

    WalkDir::new(path)
        .follow_links(true)
        // The order of the file system changes from one machine to another.
        .sort_by_file_name()
        .into_iter()
        // Excluded directories are not even opened: they may be large.
        .filter_entry(|entry| !exclusion.is_excluded(entry.path()))
        .filter_map(|found| match found {
            Err(cause) if is_hidden_by_exclusion(&cause) => None,
            Ok(entry) => (entry.file_type().is_file() && is_wanted(entry.path()))
                .then(|| Ok(entry.into_path())),
            Err(cause) => can_hide_files(&cause, is_wanted).then(|| {
                Err(WalkError {
                    walked_path: path.to_path_buf(),
                    cause,
                })
            }),
        })
        .collect()
}

/// Whether an entry the walk could not look into may hold wanted files. A
/// link back to a directory being walked hides nothing, nor does a link to
/// nothing, unless the link itself is named like a wanted file.
fn can_hide_files(error: &walkdir::Error, is_wanted: fn(&Path) -> bool) -> bool {
    let is_loop = error.loop_ancestor().is_some();
    let is_target_missing = error
        .io_error()
        .is_some_and(|io_error| io_error.kind() == ErrorKind::NotFound);
    let is_named_as_wanted = error.path().is_some_and(is_wanted);
    !is_loop && (!is_target_missing || is_named_as_wanted)
}

fn is_org(path: &Path) -> bool {
    path.extension().and_then(|ext| ext.to_str()) == Some("org") && !is_emacs_lock(path)
}

/// `a.org_archive`, where `org-archive-subtree` moves the headings of `a.org`.
fn is_org_archive(path: &Path) -> bool {
    path.extension().and_then(|ext| ext.to_str()) == Some("org_archive") && !is_emacs_lock(path)
}

/// While `a.org` has unsaved changes, Emacs keeps a lock named `.#a.org` next
/// to it: a link to nothing, or a file where links are not supported.
fn is_emacs_lock(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.starts_with(".#"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    /// The files found under `paths`, and the errors met on the way.
    fn collect(paths: &[&Path]) -> (Vec<PathBuf>, Vec<String>) {
        collect_except(&ExcludedPaths::default(), paths)
    }

    fn collect_except(excluded: &ExcludedPaths, paths: &[&Path]) -> (Vec<PathBuf>, Vec<String>) {
        let paths: Vec<PathBuf> = paths.iter().map(|path| path.to_path_buf()).collect();
        let mut files = Vec::new();
        let mut errors = Vec::new();
        for found in collect_org_files(&paths, excluded) {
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

        let result = collect(&[dir.path()]);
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

        let result = collect(&[&walked_dir]);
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
        assert_eq!(collect(&[dir.path()]), (vec![], vec![expected_error]));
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
            collect(&[dir.path()]),
            (vec![dir.path().join("notes.org")], vec![])
        );
    }

    #[cfg(unix)]
    #[test]
    fn emacs_locks_are_skipped() {
        let dir = TempDir::new().unwrap();
        let file_path = dir.path().join("a.org");
        fs::write(&file_path, "* H\n").unwrap();
        std::os::unix::fs::symlink("me@host.123:456", dir.path().join(".#a.org")).unwrap();
        fs::write(dir.path().join(".#b.org"), "me@host.123:456").unwrap();

        assert_eq!(collect(&[dir.path()]), (vec![file_path], vec![]));
    }

    #[test]
    fn excluded_paths_are_skipped_unless_given_as_files() {
        let dir = TempDir::new().unwrap();
        let archive_dir = dir.path().join("archive");
        fs::create_dir(&archive_dir).unwrap();
        let old_path = archive_dir.join("old.org");
        let notes_path = dir.path().join("notes.org");
        fs::write(&old_path, "* H\n").unwrap();
        fs::write(&notes_path, "* H\n").unwrap();
        let excluded = ExcludedPaths::new(dir.path(), &["archive".to_string()]).unwrap();

        let results =
            [dir.path(), &archive_dir, &old_path].map(|path| collect_except(&excluded, &[path]));

        let expected = [vec![notes_path], vec![], vec![old_path]];
        assert_eq!(results, expected.map(|files| (files, vec![])));
    }

    #[cfg(unix)]
    #[test]
    fn errors_in_excluded_paths_are_not_reported() {
        let dir = TempDir::new().unwrap();
        std::os::unix::fs::symlink("nowhere.org", dir.path().join("moved.org")).unwrap();
        let excluded = ExcludedPaths::new(dir.path(), &["moved.org".to_string()]).unwrap();

        assert_eq!(collect_except(&excluded, &[dir.path()]), (vec![], vec![]));
    }

    #[test]
    fn single_file() {
        let dir = TempDir::new().unwrap();
        let file_path = dir.path().join("notes.org");
        fs::write(&file_path, "* test\n").unwrap();
        assert_eq!(collect(&[&file_path]), (vec![file_path], vec![]));
    }

    #[test]
    fn ignores_non_org_files() {
        let dir = TempDir::new().unwrap();
        fs::write(dir.path().join("notes.md"), "# md").unwrap();
        fs::write(dir.path().join("notes.org"), "* org").unwrap();
        assert_eq!(
            collect(&[dir.path()]),
            (vec![dir.path().join("notes.org")], vec![])
        );
    }

    #[test]
    fn walks_subdirectories() {
        let dir = TempDir::new().unwrap();
        let sub = dir.path().join("sub");
        fs::create_dir(&sub).unwrap();
        fs::write(sub.join("deep.org"), "* H\n").unwrap();
        assert_eq!(collect(&[dir.path()]), (vec![sub.join("deep.org")], vec![]));
    }

    #[test]
    fn files_of_a_directory_are_sorted_by_name() {
        let dir = TempDir::new().unwrap();
        // Enough files for the file system to give them in another order.
        let expected: Vec<PathBuf> = (0..100)
            .map(|number| dir.path().join(format!("n{number:03}.org")))
            .collect();
        for file_path in expected.iter().rev() {
            fs::write(file_path, "* H\n").unwrap();
        }

        assert_eq!(collect(&[dir.path()]), (expected, vec![]));
    }

    #[test]
    fn file_given_several_times_is_returned_once() {
        let dir = TempDir::new().unwrap();
        let file_path = dir.path().join("b.org");
        fs::write(&file_path, "* H\n").unwrap();
        fs::write(dir.path().join("a.org"), "* H\n").unwrap();
        let dotted_path = dir.path().join(".").join("b.org");

        assert_eq!(
            collect(&[&file_path, dir.path(), &dotted_path]),
            (vec![file_path, dir.path().join("a.org")], vec![])
        );
    }

    #[cfg(unix)]
    #[test]
    fn link_to_a_file_already_found_is_skipped() {
        let dir = TempDir::new().unwrap();
        let file_path = dir.path().join("a.org");
        fs::write(&file_path, "* H\n").unwrap();
        std::os::unix::fs::symlink("a.org", dir.path().join("link.org")).unwrap();

        assert_eq!(collect(&[dir.path()]), (vec![file_path], vec![]));
    }

    #[test]
    fn given_file_is_linted_whatever_its_extension() {
        let dir = TempDir::new().unwrap();
        let file_path = dir.path().join("notes.txt");
        fs::write(&file_path, "* H\n").unwrap();

        assert_eq!(collect(&[&file_path]), (vec![file_path], vec![]));
    }
}
