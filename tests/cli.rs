use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use tempfile::TempDir;

fn run_linter(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_org-linter"))
        .args(args)
        .output()
        .unwrap()
}

/// Run from `dir`, where the configuration file is looked for.
fn run_linter_in(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_org-linter"))
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap()
}

const TWO_TOP_HEADINGS: &str = "* A\n\n* B\n";

#[test]
fn check_fails_on_missing_path() {
    let output = run_linter(&["--check", "does/not/exist"]);

    assert_eq!(output.status.code(), Some(2));
    assert_eq!(
        String::from_utf8(output.stderr).unwrap(),
        "does/not/exist: no such file or directory\n"
    );
}

#[test]
fn reports_every_missing_path() {
    let dir = TempDir::new().unwrap();
    let existing = dir.path().join("notes.org");
    fs::write(&existing, "* H\n").unwrap();

    let output = run_linter(&[existing.to_str().unwrap(), "missing-a", "missing-b"]);

    assert_eq!(output.status.code(), Some(2));
    assert_eq!(
        String::from_utf8(output.stderr).unwrap(),
        "missing-a: no such file or directory\nmissing-b: no such file or directory\n"
    );
}

#[test]
fn check_succeeds_on_clean_file() {
    let dir = TempDir::new().unwrap();
    let file_path = dir.path().join("notes.org");
    fs::write(&file_path, "* H\n").unwrap();

    let output = run_linter(&["--check", file_path.to_str().unwrap()]);

    assert_eq!(output.status.code(), Some(0));
}

#[test]
fn existing_directory_without_org_files_is_not_an_error() {
    let dir = TempDir::new().unwrap();

    let output = run_linter(&["--check", dir.path().to_str().unwrap()]);

    assert_eq!(output.status.code(), Some(0));
}

#[test]
fn add_noqa_makes_check_pass_and_is_idempotent() {
    let dir = TempDir::new().unwrap();
    let file_path = dir.path().join("notes.org");
    fs::write(&file_path, "text\n").unwrap();
    let path_arg = file_path.to_str().unwrap();

    run_linter(&["--add-noqa", path_arg]);
    let content_after_first_run = fs::read_to_string(&file_path).unwrap();
    let second_run = run_linter(&["--add-noqa", path_arg]);
    let check = run_linter(&["--check", path_arg]);

    assert_eq!(second_run.stdout, Vec::<u8>::new());
    assert_eq!(fs::read_to_string(&file_path).unwrap(), content_after_first_run);
    assert_eq!(check.status.code(), Some(0));
}

#[test]
fn fix_without_network_links_urls_with_domain() {
    let dir = TempDir::new().unwrap();
    let file_path = dir.path().join("notes.org");
    fs::write(&file_path, "* H\n\nSee https://example.com/page.\n").unwrap();

    let output = run_linter(&["--fix", "--no-network", "--select", "ORG013", file_path.to_str().unwrap()]);

    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        fs::read_to_string(&file_path).unwrap(),
        "* H\n\nSee [[https://example.com/page][example.com]].\n"
    );
}

#[test]
fn no_network_requires_fix() {
    let output = run_linter(&["--no-network", "notes.org"]);

    assert_eq!(output.status.code(), Some(2));
}

#[test]
fn ignore_option_skips_rule() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("notes.org"), TWO_TOP_HEADINGS).unwrap();

    let reported = run_linter_in(dir.path(), &["--check", "notes.org"]);
    let ignored = run_linter_in(dir.path(), &["--check", "--ignore", "ORG007", "notes.org"]);

    assert_eq!((reported.status.code(), ignored.status.code()), (Some(1), Some(0)));
}

#[test]
fn config_file_is_found_from_a_subdirectory() {
    let dir = TempDir::new().unwrap();
    let notes_dir = dir.path().join("notes");
    fs::create_dir(&notes_dir).unwrap();
    fs::write(dir.path().join(".org-linter.toml"), "ignore = [\"ORG007\"]\n").unwrap();
    fs::write(notes_dir.join("notes.org"), TWO_TOP_HEADINGS).unwrap();

    let output = run_linter_in(&notes_dir, &["--check", "notes.org"]);

    assert_eq!(output.status.code(), Some(0));
}

#[test]
fn config_file_sets_rule_parameters() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join(".org-linter.toml"), "[ORG005]\nmax_line_length = 10\n").unwrap();
    fs::write(dir.path().join("notes.org"), "* H\n\n12345678901\n").unwrap();

    let output = run_linter_in(dir.path(), &["--select", "ORG005", "notes.org"]);

    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "notes.org:3 [ORG005] Line is 11 characters (max 10)\n"
    );
}

#[test]
fn invalid_config_is_a_usage_error() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join(".org-linter.toml"), "[ORG005]\nmax_len = 10\n").unwrap();
    fs::write(dir.path().join("notes.org"), "* H\n").unwrap();

    let output = run_linter_in(dir.path(), &["--check", "notes.org"]);

    assert_eq!(output.status.code(), Some(2));
}

#[test]
fn explicit_config_must_exist() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("notes.org"), "* H\n").unwrap();

    let output = run_linter_in(dir.path(), &["--config", "missing.toml", "notes.org"]);

    assert_eq!(output.status.code(), Some(2));
}

#[test]
fn violations_go_to_stdout() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("notes.org"), "* H\n\ntext  \n").unwrap();

    let output = run_linter_in(dir.path(), &["--select", "ORG002", "notes.org"]);

    let streams = (String::from_utf8(output.stdout).unwrap(), String::from_utf8(output.stderr).unwrap());
    assert_eq!(streams, ("notes.org:3 [ORG002] Trailing whitespace\n".to_string(), String::new()));
}

#[test]
fn unknown_rule_id_is_a_usage_error() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("notes.org"), "* H\n").unwrap();

    let output = run_linter_in(dir.path(), &["--check", "--select", "ORG05", "notes.org"]);

    assert_eq!(output.status.code(), Some(2));
    assert_eq!(
        String::from_utf8(output.stderr).unwrap(),
        "unknown rule ID(s): ORG05 (see --list-rules)\n"
    );
}

#[test]
fn unknown_ignored_rule_in_config_is_a_usage_error() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join(".org-linter.toml"), "ignore = [\"ORG7\"]\n").unwrap();
    fs::write(dir.path().join("notes.org"), "* H\n").unwrap();

    let output = run_linter_in(dir.path(), &["--check", "notes.org"]);

    assert_eq!(output.status.code(), Some(2));
}

#[test]
fn fix_warns_about_unfixable_selected_rules() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("notes.org"), "* H\n").unwrap();

    let output = run_linter_in(dir.path(), &["--fix", "--select", "ORG002,ORG005", "notes.org"]);

    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        String::from_utf8(output.stderr).unwrap(),
        "warning: cannot fix automatically: ORG005\n"
    );
}
