use std::sync::Arc;

use super::Rule;
use crate::{
    document::Document, inline_markup::link_paths, line_kind::LineKind, violation::Violation,
};

/// Link types that open a file.
const FILE_LINK_PREFIXES: [&str; 3] = ["file:", "file+sys:", "file+emacs:"];

/// Paths that Org reads as files without a prefix.
const PATH_PREFIXES: [&str; 4] = ["./", "../", "/", "~/"];

/// Port through which ORG022 knows which files exist.
///
/// Reading the disk is infrastructure: keeping it behind this trait lets the
/// rule check a document that is not in a file, and be tested without disk.
pub trait FileLocator: Send + Sync {
    /// Whether a file or a directory is at `path`, as a link of the document
    /// gives it: relative to the document, absolute, or from `~`.
    fn has_file(&self, path: &str) -> bool;
}

/// For a document whose place is not known: no file is said to be missing.
pub struct UnknownFiles;

impl FileLocator for UnknownFiles {
    fn has_file(&self, _path: &str) -> bool {
        true
    }
}

/// ORG022 – Links to files must lead to one.
pub struct FileLinks {
    locator: Arc<dyn FileLocator>,
}

impl FileLinks {
    pub fn new(locator: Arc<dyn FileLocator>) -> Self {
        Self { locator }
    }
}

/// File that a link leads to, without the `::search` part. `None` for a link
/// of another type, to the document itself, or whose file cannot be known.
fn linked_file(link_path: &str) -> Option<&str> {
    let with_search = FILE_LINK_PREFIXES
        .iter()
        .find_map(|prefix| link_path.strip_prefix(prefix))
        .or_else(|| {
            PATH_PREFIXES
                .iter()
                .any(|prefix| link_path.starts_with(prefix))
                .then_some(link_path)
        })?;
    let path = with_search.split("::").next().unwrap_or(with_search);
    // `file:///home/me/a.org` holds an absolute path.
    let path = if path.starts_with("///") {
        &path[2..]
    } else {
        path
    };

    let has_variable = path.contains('$');
    (!path.is_empty() && !has_variable && !is_remote(path)).then_some(path)
}

/// `/ssh:host:/path`, which Emacs opens over the network.
fn is_remote(path: &str) -> bool {
    path.strip_prefix('/')
        .and_then(|rest| rest.split('/').next())
        .is_some_and(|first_part| first_part.contains(':'))
}

/// Whether the line starts the results of a source block: running it again
/// creates the file, which is often left out of version control.
fn is_results_keyword(line: &str, kind: LineKind) -> bool {
    const RESULTS_KEYWORD: &str = "#+RESULTS";
    kind == LineKind::Directive
        && line
            .trim_start()
            .get(..RESULTS_KEYWORD.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(RESULTS_KEYWORD))
}

impl Rule for FileLinks {
    fn id(&self) -> &str {
        "ORG022"
    }
    fn description(&self) -> &str {
        "Links to files must lead to an existing one"
    }

    fn check(&self, doc: &Document) -> Vec<Violation> {
        let kinds = doc.line_kinds();
        let is_generated = |line_idx: usize| {
            line_idx.checked_sub(1).is_some_and(|previous_idx| {
                is_results_keyword(&doc.lines[previous_idx], kinds[previous_idx])
            })
        };

        doc.lines
            .iter()
            .enumerate()
            .filter(|&(line_idx, _)| kinds[line_idx].is_org_text() && !is_generated(line_idx))
            .flat_map(|(line_idx, line)| {
                link_paths(line)
                    .iter()
                    .filter_map(|link_path| linked_file(link_path))
                    .filter(|path| !self.locator.has_file(path))
                    .map(|path| {
                        let message = format!("Link to a missing file: {path}");
                        Violation::new(self.id(), line_idx + 1, message)
                    })
                    .collect::<Vec<_>>()
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// No file exists but `here.org`.
    struct SingleFile;

    impl FileLocator for SingleFile {
        fn has_file(&self, path: &str) -> bool {
            path == "here.org"
        }
    }

    fn violations(src: &str) -> Vec<Violation> {
        FileLinks::new(Arc::new(SingleFile)).check(&Document::from_content(src))
    }

    #[test]
    fn links_to_missing_files_are_reported() {
        let content = concat!(
            "* [[file:a.png]] and [[./b.org::*Title][b]]\n",
            "[[file:here.org]] [[file:here.org::12]] [[../c]] [[file+sys:d]]\n",
            "| [[/e f.org]] | [[~/g]] | [[file:///h]] |\n",
        );

        let expected = [
            (1, "a.png"),
            (1, "./b.org"),
            (2, "../c"),
            (2, "d"),
            (3, "/e f.org"),
            (3, "~/g"),
            (3, "/h"),
        ]
        .map(|(line_no, path)| {
            Violation::new("ORG022", line_no, format!("Link to a missing file: {path}"))
        });
        assert_eq!(violations(content), expected);
    }

    #[test]
    fn other_links_are_not_checked() {
        let content = concat!(
            "[[https://a.org]] [[a.png]] [[#a]] [[id:1]] [[attachment:a.png]]\n",
            "[[file:/ssh:host:/a]] [[/scp:me@host:/a]] [[file:$DIR/a]] [[file:::*Title]]\n",
            "=[[file:a.png]]=\n",
            "# [[file:a.png]]\n",
            "#+BEGIN_SRC org\n[[file:a.png]]\n#+END_SRC\n",
            "\n#+results: plot\n[[file:plot.png]]\n",
        );
        assert_eq!(violations(content), vec![]);
    }
}
