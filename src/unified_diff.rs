//! Shows the changes between two versions of a file as a patch.

use std::fmt::Write;

use similar::TextDiff;

/// The changes from `original` to `modified` in the unified format, which
/// `patch` applies. Empty if both are the same.
///
/// ```
/// use org_linter::unified_diff::unified_diff;
///
/// let patch = unified_diff("notes.org", "* H\ntext \n", "* H\ntext\n");
///
/// assert_eq!(
///     patch,
///     "--- notes.org\n+++ notes.org\n@@ -1,2 +1,2 @@\n * H\n-text \n+text\n"
/// );
/// ```
pub fn unified_diff(path: &str, original: &str, modified: &str) -> String {
    // Not the line splitting of `similar`: it also ends lines at a carriage
    // return alone, which would give line numbers that `patch` does not share.
    let original_lines: Vec<&str> = original.split_inclusive('\n').collect();
    let modified_lines: Vec<&str> = modified.split_inclusive('\n').collect();
    let diff = TextDiff::from_slices(&original_lines, &modified_lines);

    let mut patch = String::new();
    for hunk in diff.unified_diff().iter_hunks() {
        if patch.is_empty() {
            patch = file_header(path);
        }
        let _ = writeln!(patch, "{}", hunk.header());

        for change in hunk.iter_changes() {
            let _ = write!(patch, "{}{}", change.tag(), change.value());
            if !change.value().ends_with('\n') {
                patch.push_str("\n\\ No newline at end of file\n");
            }
        }
    }
    patch
}

/// Without a tab after it, `patch` ends a name at its first space.
fn file_header(path: &str) -> String {
    let name_end = if path.contains(' ') { "\t" } else { "" };
    format!("--- {path}{name_end}\n+++ {path}{name_end}\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_texts_have_no_diff() {
        assert_eq!(unified_diff("notes.org", "* H\n", "* H\n"), "");
    }

    #[test]
    fn distant_changes_are_in_separate_hunks() {
        let original = "a \n1\n2\n3\n4\n5\n6\n7\nb \n";
        let modified = "a\n1\n2\n3\n4\n5\n6\n7\nb\n";

        assert_eq!(
            unified_diff("notes.org", original, modified),
            "--- notes.org\n+++ notes.org\n\
             @@ -1,4 +1,4 @@\n-a \n+a\n 1\n 2\n 3\n\
             @@ -6,4 +6,4 @@\n 5\n 6\n 7\n-b \n+b\n"
        );
    }

    #[test]
    fn missing_final_newline_is_told() {
        assert_eq!(
            unified_diff("notes.org", "* H", "* H\n"),
            "--- notes.org\n+++ notes.org\n\
             @@ -1 +1 @@\n-* H\n\\ No newline at end of file\n+* H\n"
        );
    }

    #[test]
    fn line_endings_are_kept() {
        assert_eq!(
            unified_diff("notes.org", "* H\r\na \r\n", "* H\r\na\r\n"),
            "--- notes.org\n+++ notes.org\n\
             @@ -1,2 +1,2 @@\n * H\r\n-a \r\n+a\r\n"
        );
    }

    #[test]
    fn carriage_return_alone_does_not_end_a_line() {
        assert_eq!(
            unified_diff("notes.org", "a\rb\nc \nd\r", "a\rb\nc\nd\r"),
            "--- notes.org\n+++ notes.org\n\
             @@ -1,3 +1,3 @@\n a\rb\n-c \n+c\n d\r\n\\ No newline at end of file\n"
        );
    }

    #[test]
    fn tab_ends_a_name_with_spaces() {
        assert_eq!(
            unified_diff("my notes.org", "a \n", "a\n"),
            "--- my notes.org\t\n+++ my notes.org\t\n@@ -1 +1 @@\n-a \n+a\n"
        );
    }
}
