use std::fs;
use std::process::{Command, Output};

use tempfile::TempDir;

fn run_linter(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_org-linter"))
        .args(args)
        .output()
        .unwrap()
}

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
