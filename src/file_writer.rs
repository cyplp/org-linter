//! Writes a file back without ever leaving it half-written.

use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::path::Path;

use tempfile::Builder;

/// Replace the content of an existing file.
///
/// The new content goes to a temporary file, then renamed over the original:
/// whatever interrupts the run (full disk, killed process), the file holds
/// either its old content or its new one. A file that cannot be replaced
/// this way is overwritten in place.
pub fn replace_content(path: &Path, content: &str) -> io::Result<()> {
    // Renaming over a symbolic link would replace the link, not its target.
    let target = fs::canonicalize(path)?;

    // Renaming only needs the directory to be writable: opening the file
    // makes sure that a read-only one is refused.
    let original = OpenOptions::new().write(true).open(&target)?;
    let metadata = original.metadata()?;
    if !is_replaceable(&metadata) {
        return fs::write(&target, content);
    }

    match rename_over(&target, &metadata, content) {
        Err(err) if can_only_be_overwritten(&err) => fs::write(&target, content),
        result => result,
    }
}

fn rename_over(target: &Path, metadata: &Metadata, content: &str) -> io::Result<()> {
    // A rename is only atomic within a file system, hence the directory of
    // the file. The name must not end in `.org`: a leftover of a killed run
    // would be linted.
    let directory = target.parent().unwrap_or(Path::new("."));
    let mut temporary = Builder::new()
        .prefix(".org-linter-")
        .suffix(".tmp")
        .tempfile_in(directory)?;

    temporary.write_all(content.as_bytes())?;
    copy_owner(metadata, temporary.as_file())?;
    temporary
        .as_file()
        .set_permissions(metadata.permissions())?;

    // Without it, a power cut could keep the rename but lose the content.
    temporary.as_file().sync_all()?;
    temporary.persist(target)?;
    Ok(())
}

/// Whether the error comes from the replacement itself, and not from the
/// content: a directory where no file can be created, an owner that cannot
/// be kept, or a file mounted on its own, as containers do.
fn can_only_be_overwritten(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        ErrorKind::PermissionDenied | ErrorKind::ResourceBusy
    )
}

/// A rename would leave the other hard links of a file with its old content.
#[cfg(unix)]
fn is_replaceable(metadata: &Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;

    metadata.is_file() && metadata.nlink() == 1
}

#[cfg(not(unix))]
fn is_replaceable(metadata: &Metadata) -> bool {
    metadata.is_file()
}

/// Give the file the owner and group of the one it replaces, which differ
/// for a file shared by a group or fixed by root.
#[cfg(unix)]
fn copy_owner(metadata: &Metadata, file: &File) -> io::Result<()> {
    use std::os::unix::fs::{fchown, MetadataExt};

    let current = file.metadata()?;
    if (current.uid(), current.gid()) == (metadata.uid(), metadata.gid()) {
        return Ok(());
    }

    fchown(file, Some(metadata.uid()), Some(metadata.gid()))
}

#[cfg(not(unix))]
fn copy_owner(_metadata: &Metadata, _file: &File) -> io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use tempfile::TempDir;

    fn dir_with_file(content: &str) -> (TempDir, PathBuf) {
        let dir = TempDir::new().unwrap();
        let file_path = dir.path().join("notes.org");
        fs::write(&file_path, content).unwrap();
        (dir, file_path)
    }

    fn file_names(dir: &TempDir) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn content_is_replaced_without_leftover() {
        let (dir, file_path) = dir_with_file("old, and longer\n");

        replace_content(&file_path, "new\n").unwrap();

        assert_eq!(
            (fs::read_to_string(&file_path).unwrap(), file_names(&dir)),
            ("new\n".to_string(), vec!["notes.org".to_string()])
        );
    }

    #[test]
    fn missing_file_is_not_created() {
        let dir = TempDir::new().unwrap();

        let result = replace_content(&dir.path().join("notes.org"), "new\n");

        assert_eq!(
            (result.map_err(|err| err.kind()), file_names(&dir)),
            (Err(ErrorKind::NotFound), vec![])
        );
    }

    #[cfg(unix)]
    #[test]
    fn permissions_are_kept() {
        use std::os::unix::fs::PermissionsExt;

        let (_dir, file_path) = dir_with_file("old\n");
        fs::set_permissions(&file_path, fs::Permissions::from_mode(0o664)).unwrap();

        replace_content(&file_path, "new\n").unwrap();

        let mode = fs::metadata(&file_path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o664);
    }

    #[cfg(unix)]
    #[test]
    fn links_still_lead_to_the_file() {
        let (dir, file_path) = dir_with_file("old\n");
        let symbolic_link = dir.path().join("symbolic.org");
        std::os::unix::fs::symlink("notes.org", &symbolic_link).unwrap();

        replace_content(&symbolic_link, "new\n").unwrap();
        let through_symbolic_link = fs::read_to_string(&file_path).unwrap();

        let hard_link = dir.path().join("hard.org");
        fs::hard_link(&file_path, &hard_link).unwrap();
        replace_content(&hard_link, "newer\n").unwrap();
        let through_hard_link = fs::read_to_string(&file_path).unwrap();

        assert_eq!(
            (
                through_symbolic_link.as_str(),
                through_hard_link.as_str(),
                fs::read_link(&symbolic_link).unwrap()
            ),
            ("new\n", "newer\n", PathBuf::from("notes.org"))
        );
    }

    #[cfg(unix)]
    #[test]
    fn file_of_a_read_only_directory_is_overwritten() {
        use std::os::unix::fs::PermissionsExt;

        let (dir, file_path) = dir_with_file("old\n");
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o555)).unwrap();

        let result = replace_content(&file_path, "new\n");

        // Restored first, for the directory to be deleted even on failure.
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
        result.unwrap();
        assert_eq!(fs::read_to_string(&file_path).unwrap(), "new\n");
    }
}
