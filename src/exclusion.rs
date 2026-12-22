//! Paths left out when directories are walked, set by `exclude` in the
//! configuration.

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use globset::{GlobBuilder, GlobSet, GlobSetBuilder};

/// A pattern of the configuration that is not a valid glob.
#[derive(Debug)]
pub struct InvalidPatternError {
    /// As written in the configuration.
    pattern: String,
    cause: globset::Error,
}

impl fmt::Display for InvalidPatternError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "invalid exclude pattern '{}': {}",
            self.pattern,
            self.cause.kind()
        )
    }
}

impl std::error::Error for InvalidPatternError {}

/// Glob patterns, relative to a root directory.
///
/// They follow `.gitignore` where it matters: a pattern without a slash
/// matches at any depth, any other from the root, and a directory is
/// excluded with all that it holds. The default excludes nothing.
#[derive(Debug, Default)]
pub struct ExcludedPaths {
    root: PathBuf,
    patterns: GlobSet,
}

impl ExcludedPaths {
    /// ```
    /// use std::path::Path;
    /// use org_linter::exclusion::ExcludedPaths;
    ///
    /// let patterns = ["archive".to_string(), "work/*.org".to_string()];
    /// let excluded = ExcludedPaths::new(Path::new("/notes"), &patterns).unwrap();
    /// let filter = excluded.under(Path::new("/notes"));
    ///
    /// let results = ["/notes/old/archive/a.org", "/notes/work/b.org", "/notes/old/work/b.org"]
    ///     .map(|path| filter.is_excluded(Path::new(path)));
    /// assert_eq!(results, [true, true, false]);
    /// ```
    pub fn new(root: &Path, patterns: &[String]) -> Result<Self, InvalidPatternError> {
        let mut builder = GlobSetBuilder::new();
        for pattern in patterns {
            let glob = GlobBuilder::new(&anchored(pattern))
                .literal_separator(true)
                .build()
                .map_err(|cause| InvalidPatternError {
                    pattern: pattern.clone(),
                    cause,
                })?;
            builder.add(glob);
        }

        Ok(Self {
            root: canonical(root),
            patterns: builder.build().map_err(|cause| InvalidPatternError {
                pattern: patterns.join(", "),
                cause,
            })?,
        })
    }

    /// The same patterns, to apply to what is found under `walked_path`.
    pub fn under<'walk>(&'walk self, walked_path: &'walk Path) -> ExclusionFilter<'walk> {
        ExclusionFilter {
            excluded: self,
            walked_path,
            absolute_walked_path: canonical(walked_path),
        }
    }

    fn contains(&self, absolute_path: &Path) -> bool {
        absolute_path
            .strip_prefix(&self.root)
            .is_ok_and(|relative_path| {
                relative_path
                    .ancestors()
                    .any(|ancestor| self.patterns.is_match(ancestor))
            })
    }
}

/// Tells which paths of a walk are excluded.
pub struct ExclusionFilter<'walk> {
    excluded: &'walk ExcludedPaths,
    walked_path: &'walk Path,
    absolute_walked_path: PathBuf,
}

impl ExclusionFilter<'_> {
    /// Only the walked path is made canonical, not what is found under it: a
    /// link is excluded by its own name, not by the one of its target.
    pub fn is_excluded(&self, found_path: &Path) -> bool {
        found_path
            .strip_prefix(self.walked_path)
            .is_ok_and(|relative_path| {
                self.excluded
                    .contains(&self.absolute_walked_path.join(relative_path))
            })
    }
}

fn canonical(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// The pattern as a glob matching from the root.
fn anchored(pattern: &str) -> String {
    // `archive/**` excludes the content of `archive`. Excluding the directory
    // itself does the same, without walking it.
    let entry_pattern = pattern
        .strip_suffix("/**")
        .unwrap_or(pattern)
        .trim_end_matches('/');

    if entry_pattern.contains('/') {
        let from_root = entry_pattern.strip_prefix("./").unwrap_or(entry_pattern);
        from_root.trim_start_matches('/').to_string()
    } else if pattern.ends_with("/**") {
        entry_pattern.to_string()
    } else {
        format!("**/{entry_pattern}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PATHS: [&str; 6] = [
        "archive/a.org",
        "notes/archive/b.org",
        "notes/archive/2020/c.org",
        "notes/draft.org",
        "notes/d.org",
        "draft.org",
    ];

    /// The paths, among `PATHS`, that `pattern` excludes.
    fn excluded_by(pattern: &str) -> Vec<&'static str> {
        let root = Path::new("/nowhere");
        let excluded = ExcludedPaths::new(root, &[pattern.to_string()]).unwrap();
        PATHS
            .into_iter()
            .filter(|path| excluded.contains(&root.join(path)))
            .collect()
    }

    #[test]
    fn pattern_without_slash_matches_at_any_depth() {
        let results = ["archive", "archive/", "draft.org", "d*.org"].map(excluded_by);

        let archives = vec![PATHS[0], PATHS[1], PATHS[2]];
        let expected = [
            archives.clone(),
            archives,
            vec![PATHS[3], PATHS[5]],
            vec![PATHS[3], PATHS[4], PATHS[5]],
        ];
        assert_eq!(results, expected);
    }

    #[test]
    fn pattern_with_slash_matches_from_the_root() {
        let results = [
            "archive/**",
            "/archive",
            "./archive/a.org",
            "notes/*.org",
            "**/2020/**",
        ]
        .map(excluded_by);

        let expected = [
            vec![PATHS[0]],
            vec![PATHS[0]],
            vec![PATHS[0]],
            vec![PATHS[3], PATHS[4]],
            vec![PATHS[2]],
        ];
        assert_eq!(results, expected);
    }

    #[test]
    fn paths_outside_the_root_are_not_excluded() {
        let excluded = ExcludedPaths::new(Path::new("/nowhere"), &["archive".to_string()]).unwrap();

        assert!(!excluded.contains(Path::new("/elsewhere/archive/a.org")));
    }

    #[test]
    fn invalid_pattern_is_an_error() {
        let result = ExcludedPaths::new(Path::new("/nowhere"), &["a[".to_string()]);

        assert_eq!(
            result.unwrap_err().to_string(),
            "invalid exclude pattern 'a[': unclosed character class; missing ']'"
        );
    }
}
