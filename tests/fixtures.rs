//! Checks and fixes the files of `tests/fixtures/`, written like those
//! people keep: an org-roam note, an agenda, a literate configuration...
//!
//! Each `<name>.org` comes with `<name>.check`, what the command prints for
//! it, and `<name>.fixed`, what `--fix --no-network` makes of it.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use org_linter::linter::{check_file, fix_file, LintOptions};
use org_linter::rules::all_rules;
use tempfile::TempDir;

fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
}

/// Names of the fixtures, without their extension.
fn fixture_names() -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(fixtures_dir())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "org"))
        .map(|path| path.file_stem().unwrap().to_str().unwrap().to_string())
        .collect();
    names.sort();
    assert!(!names.is_empty());
    names
}

fn read_fixture(name: &str, extension: &str) -> String {
    fs::read_to_string(fixtures_dir().join(format!("{name}.{extension}"))).unwrap()
}

/// Content of the fixture once fixed `run_count` times, and the number of
/// fixes of the last run. The default options never use the network.
fn fix_fixture(name: &str, run_count: usize) -> (String, usize) {
    let dir = TempDir::new().unwrap();
    let file_path = dir.path().join("notes.org");
    fs::write(&file_path, read_fixture(name, "org")).unwrap();

    let mut last_fix_count = 0;
    for _ in 0..run_count {
        last_fix_count = fix_file(&file_path, &LintOptions::default()).unwrap();
    }

    (fs::read_to_string(&file_path).unwrap(), last_fix_count)
}

#[test]
fn fixtures_give_the_expected_report() {
    for name in fixture_names() {
        // From the directory of the fixture, for the report to hold its name
        // only, with an empty configuration to depend on no other one.
        let output = Command::new(env!("CARGO_BIN_EXE_org-linter"))
            .current_dir(fixtures_dir())
            .args(["--config", "empty.toml", &format!("{name}.org")])
            .output()
            .unwrap();

        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            read_fixture(&name, "check"),
            "{name}"
        );
    }
}

#[test]
fn fixtures_are_fixed_as_expected() {
    for name in fixture_names() {
        let (fixed_content, _) = fix_fixture(&name, 1);

        assert_eq!(fixed_content, read_fixture(&name, "fixed"), "{name}");
    }
}

#[test]
fn clean_fixtures_are_not_modified() {
    let clean_names: Vec<String> = fixture_names()
        .into_iter()
        .filter(|name| read_fixture(name, "check").is_empty())
        .collect();
    assert!(!clean_names.is_empty());

    for name in clean_names {
        assert_eq!(
            fix_fixture(&name, 1),
            (read_fixture(&name, "org"), 0),
            "{name}"
        );
    }
}

#[test]
fn fix_leaves_nothing_to_fix() {
    let options = LintOptions::default();
    let fixable_ids: Vec<String> = all_rules(&options.settings, options.title_resolver.clone())
        .iter()
        .filter(|rule| rule.as_fixable().is_some())
        .map(|rule| rule.id().to_string())
        .collect();

    for name in fixture_names() {
        let remaining_fixable: Vec<_> =
            check_file(&fixtures_dir().join(format!("{name}.fixed")), &options)
                .unwrap()
                .violations
                .into_iter()
                .filter(|violation| fixable_ids.contains(&violation.rule))
                .collect();
        let (_, second_fix_count) = fix_fixture(&name, 2);

        assert_eq!((remaining_fixable, second_fix_count), (vec![], 0), "{name}");
    }
}

/// Aligns every table of the file given on the command line, outside
/// blocks, and prints the result.
const ALIGN_TABLES: &str = r#"
(let ((coding-system-for-read 'utf-8-unix) (coding-system-for-write 'utf-8-unix))
  (require 'org)
  (setq org-startup-folded nil)
  (insert-file-contents (pop command-line-args-left))
  (org-mode)
  (goto-char (point-min))
  (while (re-search-forward "^[ \t]*|" nil t)
    (when (org-at-table-p)
      (org-table-align)
      (goto-char (org-table-end))))
  (princ (buffer-substring-no-properties (point-min) (point-max))))
"#;

/// Run with `cargo test -- --ignored` when a fixture with tables changes.
#[test]
#[ignore = "needs Emacs"]
fn fixed_tables_are_aligned_like_emacs() {
    for name in fixture_names() {
        let output = Command::new("emacs")
            .args(["--batch", "-Q", "--eval", ALIGN_TABLES])
            .arg(fixtures_dir().join(format!("{name}.fixed")))
            .output()
            .unwrap();

        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            read_fixture(&name, "fixed"),
            "{name}"
        );
    }
}
