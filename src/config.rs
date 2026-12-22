//! The `.org-linter.toml` configuration file.
//!
//! ```toml
//! enable = ["ORG002"]
//! ignore = ["ORG007"]
//! exclude = ["archive/**"]
//!
//! [ORG003]
//! tab_width = 4
//!
//! [ORG004]
//! max_blank_lines = 2
//!
//! [ORG005]
//! max_line_length = 100
//!
//! [ORG012]
//! descriptive_links = false
//!
//! [ORG013]
//! timeout_secs = 5
//!
//! [ORG028]
//! keyword_case = "upper"
//! ```

use std::fmt;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::rules::{KeywordCase, RuleSettings};

pub const CONFIG_FILE_NAME: &str = ".org-linter.toml";

/// Content of a configuration file. Every field is optional: what is not set
/// keeps the default of the rule.
#[derive(Debug, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Rule IDs run besides those enabled by default.
    #[serde(default)]
    pub enable: Vec<String>,
    /// Rule IDs never run.
    #[serde(default)]
    pub ignore: Vec<String>,
    /// Glob patterns of the paths skipped when walking directories.
    #[serde(default)]
    pub exclude: Vec<String>,
    #[serde(default, rename = "ORG003")]
    pub hard_tabs: HardTabsConfig,
    #[serde(default, rename = "ORG004")]
    pub blank_lines: BlankLinesConfig,
    #[serde(default, rename = "ORG005")]
    pub line_length: LineLengthConfig,
    #[serde(default, rename = "ORG012")]
    pub table_format: TableFormatConfig,
    #[serde(default, rename = "ORG013")]
    pub bare_url: BareUrlConfig,
    #[serde(default, rename = "ORG028")]
    pub keyword_case: KeywordCaseConfig,
}

#[derive(Debug, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HardTabsConfig {
    pub tab_width: Option<usize>,
}

#[derive(Debug, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BlankLinesConfig {
    pub max_blank_lines: Option<usize>,
}

#[derive(Debug, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LineLengthConfig {
    pub max_line_length: Option<usize>,
}

#[derive(Debug, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TableFormatConfig {
    /// Named after `org-link-descriptive`, whose value it must match.
    pub descriptive_links: Option<bool>,
}

#[derive(Debug, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BareUrlConfig {
    pub timeout_secs: Option<u64>,
}

#[derive(Debug, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeywordCaseConfig {
    pub keyword_case: Option<KeywordCase>,
}

#[derive(Debug)]
pub enum ConfigError {
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    Parse {
        path: PathBuf,
        source: toml::de::Error,
    },
}

impl fmt::Display for ConfigError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConfigError::Read { path, source } => {
                write!(
                    formatter,
                    "{}: cannot read configuration: {source}",
                    path.display()
                )
            }
            ConfigError::Parse { path, source } => {
                write!(
                    formatter,
                    "{}: invalid configuration: {source}",
                    path.display()
                )
            }
        }
    }
}

impl std::error::Error for ConfigError {}

impl Config {
    /// Read and parse a configuration file.
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        let text = std::fs::read_to_string(path).map_err(|source| ConfigError::Read {
            path: path.to_path_buf(),
            source,
        })?;
        toml::from_str(&text).map_err(|source| ConfigError::Parse {
            path: path.to_path_buf(),
            source,
        })
    }

    /// Rule settings overridden by what this configuration sets.
    ///
    /// ```
    /// use org_linter::config::{Config, LineLengthConfig};
    /// use org_linter::rules::RuleSettings;
    ///
    /// let config = Config {
    ///     line_length: LineLengthConfig { max_line_length: Some(80) },
    ///     ..Config::default()
    /// };
    ///
    /// let expected = RuleSettings { max_line_length: 80, ..RuleSettings::default() };
    /// assert_eq!(config.apply_to(RuleSettings::default()), expected);
    /// ```
    pub fn apply_to(&self, settings: RuleSettings) -> RuleSettings {
        RuleSettings {
            tab_width: self.hard_tabs.tab_width.unwrap_or(settings.tab_width),
            max_blank_lines: self
                .blank_lines
                .max_blank_lines
                .unwrap_or(settings.max_blank_lines),
            max_line_length: self
                .line_length
                .max_line_length
                .unwrap_or(settings.max_line_length),
            has_descriptive_links: self
                .table_format
                .descriptive_links
                .unwrap_or(settings.has_descriptive_links),
            keyword_case: self
                .keyword_case
                .keyword_case
                .unwrap_or(settings.keyword_case),
        }
    }
}

/// Find the configuration file for a run started in `start_dir`.
///
/// Like most linters, the closest file wins, looking from `start_dir` up to
/// the root: running from a subdirectory of a project still uses its file.
pub fn discover(start_dir: &Path) -> Option<PathBuf> {
    start_dir
        .ancestors()
        .map(|dir| dir.join(CONFIG_FILE_NAME))
        .find(|candidate| candidate.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    fn write_config(dir: &Path, text: &str) -> PathBuf {
        let path = dir.join(CONFIG_FILE_NAME);
        fs::write(&path, text).unwrap();
        path
    }

    #[test]
    fn load_full_config() {
        let dir = TempDir::new().unwrap();
        let path = write_config(
            dir.path(),
            "enable = [\"ORG002\"]\nignore = [\"ORG007\"]\nexclude = [\"archive/**\"]\n[ORG003]\ntab_width = 4\n[ORG004]\nmax_blank_lines = 2\n\
             [ORG005]\nmax_line_length = 100\n[ORG012]\ndescriptive_links = false\n\
             [ORG013]\ntimeout_secs = 5\n[ORG028]\nkeyword_case = \"upper\"\n",
        );

        let expected = Config {
            enable: vec!["ORG002".to_string()],
            ignore: vec!["ORG007".to_string()],
            exclude: vec!["archive/**".to_string()],
            hard_tabs: HardTabsConfig { tab_width: Some(4) },
            blank_lines: BlankLinesConfig {
                max_blank_lines: Some(2),
            },
            line_length: LineLengthConfig {
                max_line_length: Some(100),
            },
            table_format: TableFormatConfig {
                descriptive_links: Some(false),
            },
            bare_url: BareUrlConfig {
                timeout_secs: Some(5),
            },
            keyword_case: KeywordCaseConfig {
                keyword_case: Some(KeywordCase::Upper),
            },
        };
        assert_eq!(Config::load(&path).unwrap(), expected);
    }

    #[test]
    fn empty_config_is_default() {
        let dir = TempDir::new().unwrap();
        let path = write_config(dir.path(), "");
        assert_eq!(Config::load(&path).unwrap(), Config::default());
    }

    #[test]
    fn unknown_key_is_rejected() {
        let dir = TempDir::new().unwrap();
        let path = write_config(dir.path(), "[ORG005]\nmax_len = 100\n");
        assert!(matches!(
            Config::load(&path),
            Err(ConfigError::Parse { .. })
        ));
    }

    #[test]
    fn missing_file_is_a_read_error() {
        let dir = TempDir::new().unwrap();
        let result = Config::load(&dir.path().join(CONFIG_FILE_NAME));
        assert!(matches!(result, Err(ConfigError::Read { .. })));
    }

    #[test]
    fn apply_overrides_only_what_is_set() {
        let config = Config {
            line_length: LineLengthConfig {
                max_line_length: Some(80),
            },
            ..Config::default()
        };

        let expected = RuleSettings {
            max_line_length: 80,
            ..RuleSettings::default()
        };
        assert_eq!(config.apply_to(RuleSettings::default()), expected);
    }

    #[test]
    fn discover_finds_closest_file_in_parents() {
        let dir = TempDir::new().unwrap();
        let path = write_config(dir.path(), "");
        let nested = dir.path().join("notes").join("2026");
        fs::create_dir_all(&nested).unwrap();

        assert_eq!(discover(&nested), Some(path));
    }
}
