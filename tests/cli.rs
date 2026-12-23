use std::fs;
use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::thread;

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

/// `path` with the separators of the system, as found by walking a directory.
fn native_path(path: &str) -> String {
    path.replace('/', std::path::MAIN_SEPARATOR_STR)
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
    assert_eq!(
        fs::read_to_string(&file_path).unwrap(),
        content_after_first_run
    );
    assert_eq!(check.status.code(), Some(0));
}

#[test]
fn fix_does_not_use_the_network_by_default() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let host = listener.local_addr().unwrap();
    let url = format!("http://{host}/page");

    let content = fix_bare_url(&url, &[]);

    // A connection would wait here, even if nothing ever accepted it.
    listener.set_nonblocking(true).unwrap();
    let connection_error = listener.accept().map(|_| ()).map_err(|err| err.kind());
    assert_eq!(
        (content, connection_error),
        (
            format!("* H\n\nSee [[{url}][{host}]].\n"),
            Err(ErrorKind::WouldBlock)
        )
    );
}

#[test]
fn fetch_titles_describes_links_by_the_title_of_their_page() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/page", listener.local_addr().unwrap());
    // Not joined: it would wait forever if the linter did not connect.
    thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        answer_with_title(stream);
    });

    let content = fix_bare_url(&url, &["--fetch-titles"]);

    assert_eq!(content, format!("* H\n\nSee [[{url}][My page]].\n"));
}

#[test]
fn titles_of_several_files_are_fetched_together() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    // Answers only once both pages are asked for.
    thread::spawn(move || {
        let streams: Vec<TcpStream> = listener.incoming().take(2).map(Result::unwrap).collect();
        for stream in streams {
            answer_with_title(stream);
        }
    });

    let dir = TempDir::new().unwrap();
    let file_names = ["one.org", "two.org"];
    for file_name in file_names {
        let content = format!("* H\n\nSee {address}/{file_name}.\n");
        fs::write(dir.path().join(file_name), content).unwrap();
    }

    fix_bare_urls_in(dir.path(), &["--fetch-titles", "."]);

    let contents = file_names.map(|name| fs::read_to_string(dir.path().join(name)).unwrap());
    let expected = file_names.map(|name| format!("* H\n\nSee [[{address}/{name}][My page]].\n"));
    assert_eq!(contents, expected);
}

/// Answer a request with a page titled `My page`.
fn answer_with_title(mut stream: TcpStream) {
    // The request is read first: closing with unread data resets the
    // connection.
    let request_lines = BufReader::new(stream.try_clone().unwrap()).lines();
    request_lines
        .map_while(Result::ok)
        .take_while(|line| !line.is_empty())
        .for_each(drop);

    let body = "<title>My page</title>";
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
}

/// Fix the bare URLs of the files of `dir`.
fn fix_bare_urls_in(dir: &Path, args: &[&str]) {
    Command::new(env!("CARGO_BIN_EXE_org-linter"))
        .current_dir(dir)
        // Local URLs must be reached directly, whatever proxy the system has.
        .env("NO_PROXY", "127.0.0.1")
        .args(["--fix", "--select", "ORG013"])
        .args(args)
        .output()
        .unwrap();
}

/// Content of a file holding `url` once fixed with `options`.
fn fix_bare_url(url: &str, options: &[&str]) -> String {
    let dir = TempDir::new().unwrap();
    let file_path = dir.path().join("notes.org");
    fs::write(&file_path, format!("* H\n\nSee {url}.\n")).unwrap();

    fix_bare_urls_in(dir.path(), &[&["notes.org"], options].concat());

    fs::read_to_string(&file_path).unwrap()
}

#[test]
fn fetch_titles_requires_fix_or_diff() {
    let output = run_linter(&["--fetch-titles", "notes.org"]);

    // A missing file has the same status.
    let is_requirement = stderr_of(&output).contains("<--fix|--diff>");
    assert_eq!((output.status.code(), is_requirement), (Some(2), true));
}

#[test]
fn ignore_option_skips_rule() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("notes.org"), TWO_TOP_HEADINGS).unwrap();

    let reported = run_linter_in(dir.path(), &["--check", "notes.org"]);
    let ignored = run_linter_in(dir.path(), &["--check", "--ignore", "ORG007", "notes.org"]);

    assert_eq!(
        (reported.status.code(), ignored.status.code()),
        (Some(1), Some(0))
    );
}

#[test]
fn config_file_is_found_from_a_subdirectory() {
    let dir = TempDir::new().unwrap();
    let notes_dir = dir.path().join("notes");
    fs::create_dir(&notes_dir).unwrap();
    fs::write(
        dir.path().join(".org-linter.toml"),
        "ignore = [\"ORG007\"]\n",
    )
    .unwrap();
    fs::write(notes_dir.join("notes.org"), TWO_TOP_HEADINGS).unwrap();

    let output = run_linter_in(&notes_dir, &["--check", "notes.org"]);

    assert_eq!(output.status.code(), Some(0));
}

#[test]
fn excluded_paths_are_relative_to_the_discovered_config() {
    let dir = TempDir::new().unwrap();
    let archive_dir = dir.path().join("notes").join("archive");
    fs::create_dir_all(&archive_dir).unwrap();
    fs::write(archive_dir.join("old.org"), "* H  \n").unwrap();
    fs::write(dir.path().join("notes").join("new.org"), "* H  \n").unwrap();
    fs::write(
        dir.path().join(".org-linter.toml"),
        "exclude = [\"notes/archive/**\"]\n",
    )
    .unwrap();

    let from_root = run_linter_in(dir.path(), &["."]);
    let from_subdirectory = run_linter_in(&dir.path().join("notes"), &["."]);

    let expected = [native_path("./notes/new.org"), native_path("./new.org")]
        .map(|path| format!("{path}:1: [ORG002] Trailing whitespace\n"));
    assert_eq!(
        [stdout_of(&from_root), stdout_of(&from_subdirectory)],
        expected
    );
}

#[test]
fn invalid_exclude_pattern_is_a_usage_error() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("notes.org"), "* H\n").unwrap();
    fs::write(dir.path().join(".org-linter.toml"), "exclude = [\"a[\"]\n").unwrap();

    let output = run_linter_in(dir.path(), &["--check", "."]);

    assert_eq!(
        (
            output.status.code(),
            String::from_utf8(output.stderr).unwrap()
        ),
        (
            Some(2),
            "invalid exclude pattern 'a[': unclosed character class; missing ']'\n".to_string()
        )
    );
}

#[test]
fn config_file_sets_rule_parameters() {
    let dir = TempDir::new().unwrap();
    fs::write(
        dir.path().join(".org-linter.toml"),
        "[ORG005]\nmax_line_length = 10\n",
    )
    .unwrap();
    fs::write(dir.path().join("notes.org"), "* H\n\n1234567890 2\n").unwrap();

    let output = run_linter_in(dir.path(), &["--select", "ORG005", "notes.org"]);

    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "notes.org:3: [ORG005] Line is 12 characters (max 10)\n"
    );
}

#[test]
fn invalid_config_is_a_usage_error() {
    let dir = TempDir::new().unwrap();
    fs::write(
        dir.path().join(".org-linter.toml"),
        "[ORG005]\nmax_len = 10\n",
    )
    .unwrap();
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

    let streams = (
        String::from_utf8(output.stdout).unwrap(),
        String::from_utf8(output.stderr).unwrap(),
    );
    assert_eq!(
        streams,
        (
            "notes.org:3: [ORG002] Trailing whitespace\n".to_string(),
            String::new()
        )
    );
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
fn enabling_a_rule_in_config_keeps_the_default_ones() {
    let dir = TempDir::new().unwrap();
    fs::write(
        dir.path().join(".org-linter.toml"),
        "enable = [\"ORG002\"]\n",
    )
    .unwrap();
    fs::write(dir.path().join("notes.org"), "* A\n\ntext  \n\n* B\n").unwrap();

    let output = run_linter_in(dir.path(), &["notes.org"]);

    assert_eq!(
        stdout_of(&output),
        concat!(
            "notes.org:3: [ORG002] Trailing whitespace\n",
            "notes.org:5: [ORG007] Multiple top-level headings in the same document\n",
        )
    );
}

#[test]
fn unknown_rule_in_config_is_a_usage_error() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("notes.org"), "* H\n").unwrap();

    let results = ["ignore", "enable"].map(|key| {
        let config = format!("{key} = [\"ORG7\"]\n");
        fs::write(dir.path().join(".org-linter.toml"), config).unwrap();
        let output = run_linter_in(dir.path(), &["--check", "notes.org"]);
        (
            output.status.code(),
            String::from_utf8(output.stderr).unwrap(),
        )
    });

    let expected = (
        Some(2),
        "unknown rule ID(s): ORG7 (see --list-rules)\n".to_string(),
    );
    assert_eq!(results, [expected.clone(), expected]);
}

#[test]
fn invalid_options_are_reported_without_org_files() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("bad.toml"), "ignore = [\"ORG05\"]\n").unwrap();
    fs::create_dir(dir.path().join("empty")).unwrap();
    let option_sets = [
        ["--config", "missing.toml"],
        ["--config", "bad.toml"],
        ["--select", "ORG05"],
        ["--ignore", "ORG05"],
    ];

    let outcomes = option_sets.map(|[option, value]| {
        let output = run_linter_in(dir.path(), &[option, value, "empty"]);
        (
            output.status.code(),
            String::from_utf8(output.stderr).unwrap(),
        )
    });

    let unknown_rule = "unknown rule ID(s): ORG05 (see --list-rules)\n";
    // The system words this error, differently on Windows.
    let not_found = fs::read(dir.path().join("missing.toml")).unwrap_err();
    let missing_config = format!("missing.toml: cannot read configuration: {not_found}\n");
    let expected = [
        missing_config.as_str(),
        unknown_rule,
        unknown_rule,
        unknown_rule,
    ]
    .map(|message| (Some(2), message.to_string()));
    assert_eq!(outcomes, expected);
}

#[test]
fn fix_warns_about_unfixable_selected_rules() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("notes.org"), "* H\n").unwrap();

    for mode in ["--fix", "--diff"] {
        let output = run_linter_in(
            dir.path(),
            &[mode, "--select", "ORG002,ORG005", "notes.org"],
        );

        assert_eq!(
            (output.status.code(), stderr_of(&output)),
            (
                Some(0),
                "warning: cannot fix automatically: ORG005\n".to_string()
            ),
            "{mode}"
        );
    }
}

#[test]
fn fix_reports_remaining_violations_and_fails() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("fixable.org"), "* H  \n").unwrap();
    fs::write(dir.path().join("notes.org"), "* A  \n\ntext\n** B\n").unwrap();

    let outcomes = ["fixable.org", "notes.org"].map(|path| {
        let output = run_linter_in(dir.path(), &["--fix", path]);
        (output.status.code(), stdout_of(&output))
    });

    let expected = [
        (Some(0), "fixable.org: fixed 1 issue(s)\n".to_string()),
        (
            Some(1),
            "notes.org: fixed 1 issue(s)\n\
             notes.org:4: [ORG006] Heading should be preceded by a blank line\n"
                .to_string(),
        ),
    ];
    assert_eq!(outcomes, expected);
}

fn stderr_of(output: &Output) -> String {
    String::from_utf8(output.stderr.clone()).unwrap()
}

fn stdout_of(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).unwrap()
}

#[test]
fn check_reports_violations_and_fails() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("notes.org"), "text\n* A\n").unwrap();

    let output = run_linter_in(
        dir.path(),
        &["--check", "--select", "ORG006,ORG008,ORG010", "notes.org"],
    );

    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        stdout_of(&output),
        "notes.org:1: [ORG008] First content line should be a heading or #+TITLE\n\
         notes.org:2: [ORG006] Heading should be preceded by a blank line\n"
    );
}

#[test]
fn closed_stdout_keeps_exit_status_without_panic() {
    let dir = TempDir::new().unwrap();
    let file_path = dir.path().join("notes.org");
    // More output than a pipe holds (64 KiB on Linux): the linter is still
    // writing when the reader goes away, whatever the timing.
    fs::write(&file_path, format!("* H\n\n{}", "text  \n".repeat(5000))).unwrap();

    let mut child = Command::new(env!("CARGO_BIN_EXE_org-linter"))
        .args(["--check", file_path.to_str().unwrap()])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // What `head` does once it has read enough.
    drop(child.stdout.take());
    let output = child.wait_with_output().unwrap();

    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!((output.status.code(), stderr), (Some(1), String::new()));
}

/// Latin-1 text: org-linter only reads UTF-8.
const LATIN1_CONTENT: &[u8] = b"* Caf\xe9\n";

#[test]
fn unreadable_file_is_an_error_in_every_mode() {
    let dir = TempDir::new().unwrap();
    let file_path = dir.path().join("latin1.org");
    fs::write(&file_path, LATIN1_CONTENT).unwrap();
    let path_arg = file_path.to_str().unwrap();

    let results: Vec<(Option<i32>, String)> = [
        None,
        Some("--check"),
        Some("--fix"),
        Some("--add-noqa"),
        Some("--stats"),
    ]
    .into_iter()
    .map(|mode| {
        let args: Vec<&str> = mode.into_iter().chain([path_arg]).collect();
        let output = run_linter(&args);
        (
            output.status.code(),
            String::from_utf8(output.stderr).unwrap(),
        )
    })
    .collect();

    let expected = (
        Some(2),
        format!("{path_arg}: error reading file: stream did not contain valid UTF-8\n"),
    );
    assert_eq!(results, vec![expected; 5]);
}

#[test]
fn errors_prevail_over_violations() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("latin1.org"), LATIN1_CONTENT).unwrap();
    fs::write(dir.path().join("notes.org"), "* A\n* B\n").unwrap();

    let output = run_linter_in(dir.path(), &["--check", "--select", "ORG007", "."]);

    assert_eq!(
        (output.status.code(), stdout_of(&output)),
        (
            Some(2),
            format!(
                "{}:2: [ORG007] Multiple top-level headings in the same document\n",
                native_path("./notes.org")
            )
        )
    );
}

#[cfg(unix)]
#[test]
fn fix_fails_when_a_file_cannot_be_written() {
    use std::os::unix::fs::PermissionsExt;

    let dir = TempDir::new().unwrap();
    let file_path = dir.path().join("read-only.org");
    let content = "* H\n\ntext  \n";
    fs::write(&file_path, content).unwrap();
    fs::set_permissions(&file_path, fs::Permissions::from_mode(0o444)).unwrap();
    let path_arg = file_path.to_str().unwrap();

    let output = run_linter(&["--fix", path_arg]);

    assert_eq!(
        (
            output.status.code(),
            String::from_utf8(output.stderr.clone()).unwrap(),
            stdout_of(&output),
            fs::read_to_string(&file_path).unwrap()
        ),
        (
            Some(2),
            format!("{path_arg}: error writing file: Permission denied (os error 13)\n"),
            String::new(),
            content.to_string()
        )
    );
}

#[cfg(unix)]
#[test]
fn interrupted_write_keeps_the_original_file() {
    let dir = TempDir::new().unwrap();
    let file_path = dir.path().join("notes.org");
    let content = "text  \n".repeat(1000);
    fs::write(&file_path, &content).unwrap();

    // The system kills the process once it has written one block of a file.
    let status = Command::new("sh")
        .args([
            "-c",
            "ulimit -f 1; exec \"$0\" --fix --select ORG002 \"$1\"",
        ])
        .arg(env!("CARGO_BIN_EXE_org-linter"))
        .arg(&file_path)
        .status()
        .unwrap();

    assert_eq!(
        (status.success(), fs::read_to_string(&file_path).unwrap()),
        (false, content)
    );
}

#[cfg(unix)]
#[test]
fn unreadable_directory_fails_check() {
    use std::os::unix::fs::PermissionsExt;

    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("notes.org"), "* H\n").unwrap();
    let private_dir = dir.path().join("private");
    fs::create_dir(&private_dir).unwrap();
    fs::set_permissions(&private_dir, fs::Permissions::from_mode(0o000)).unwrap();

    let output = run_linter_in(dir.path(), &["--check", "."]);
    // Before asserting, so that the temporary directory can be removed.
    fs::set_permissions(&private_dir, fs::Permissions::from_mode(0o755)).unwrap();

    assert_eq!(
        (
            output.status.code(),
            String::from_utf8(output.stderr).unwrap()
        ),
        (
            Some(2),
            "./private: Permission denied (os error 13)\n".to_string()
        )
    );
}

#[test]
fn file_level_violation_points_to_the_first_line() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("notes.org"), "* A").unwrap();

    let output = run_linter_in(dir.path(), &["--select", "ORG009", "notes.org"]);

    assert_eq!(
        stdout_of(&output),
        "notes.org:1: [ORG009] File does not end with a newline\n"
    );
}

#[test]
fn report_without_check_succeeds_despite_violations() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("notes.org"), "* A\n* B\n").unwrap();

    let output = run_linter_in(dir.path(), &["--select", "ORG007", "notes.org"]);

    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        stdout_of(&output),
        "notes.org:2: [ORG007] Multiple top-level headings in the same document\n"
    );
}

#[test]
fn fix_keeps_crlf_line_endings_and_byte_order_mark() {
    let dir = TempDir::new().unwrap();
    let file_path = dir.path().join("notes.org");
    fs::write(&file_path, "\u{FEFF}* H\r\n\r\ntext  \r\nmore\r\n").unwrap();

    let fix_output = run_linter_in(dir.path(), &["--fix", "notes.org"]);
    let check_output = run_linter_in(dir.path(), &["--check", "notes.org"]);

    assert_eq!(
        (
            stdout_of(&fix_output),
            fs::read_to_string(&file_path).unwrap(),
            stdout_of(&check_output),
        ),
        (
            "notes.org: fixed 1 issue(s)\n".to_string(),
            "\u{FEFF}* H\r\n\r\ntext\r\nmore\r\n".to_string(),
            String::new(),
        )
    );
}

#[test]
fn fix_rewrites_files_found_in_directory() {
    let dir = TempDir::new().unwrap();
    let sub_dir = dir.path().join("sub");
    fs::create_dir(&sub_dir).unwrap();
    fs::write(sub_dir.join("notes.org"), "* A  \n\n\n\ntext\t1\n").unwrap();
    fs::write(sub_dir.join("notes.md"), "trailing  \n").unwrap();

    let output = run_linter_in(dir.path(), &["--fix", "sub"]);

    let contents = (
        fs::read_to_string(sub_dir.join("notes.org")).unwrap(),
        fs::read_to_string(sub_dir.join("notes.md")).unwrap(),
    );
    assert_eq!(
        stdout_of(&output),
        format!("{}: fixed 4 issue(s)\n", native_path("sub/notes.org"))
    );
    assert_eq!(
        contents,
        ("* A\n\ntext    1\n".to_string(), "trailing  \n".to_string())
    );
}

#[test]
fn stats_prints_org_table_sorted_by_count() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("a.org"), "* A  \n* B  \n").unwrap();

    let output = run_linter_in(
        dir.path(),
        &["--stats", "--select", "ORG002,ORG007", "a.org"],
    );

    assert_eq!(
        stdout_of(&output),
        "| Rule   | Occurrences |\n\
         |--------+-------------|\n\
         | ORG002 |           2 |\n\
         | ORG007 |           1 |\n"
    );
}

#[test]
fn linked_files_are_looked_for_from_the_document() {
    let dir = TempDir::new().unwrap();
    fs::create_dir(dir.path().join("notes")).unwrap();
    fs::write(dir.path().join("image.png"), "").unwrap();
    fs::write(
        dir.path().join("notes/a.org"),
        "[[file:../image.png]]\n[[file:image.png]]\n",
    )
    .unwrap();

    let output = run_linter_in(
        dir.path(),
        &["--check", "--select", "ORG022", "notes/a.org"],
    );

    assert_eq!(
        stdout_of(&output),
        "notes/a.org:2: [ORG022] Link to a missing file: image.png\n"
    );
}

/// A note whose file has an ID, with a line of text.
fn note(id: &str, text: &str) -> String {
    format!(":PROPERTIES:\n:ID: {id}\n:END:\n\n{text}\n")
}

#[test]
fn ids_are_compared_across_files() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("a.org"), note("1", "a")).unwrap();
    fs::write(dir.path().join("b.org"), note("1", "b")).unwrap();

    let together = run_linter_in(dir.path(), &["--select", "ORG020", "a.org", "b.org"]);
    let alone = run_linter_in(dir.path(), &["--select", "ORG020", "b.org"]);

    assert_eq!(
        [stdout_of(&together), stdout_of(&alone)],
        [
            "b.org:2: [ORG020] Duplicate ID: 1 (first in a.org, line 2)\n",
            ""
        ]
    );
}

#[test]
fn fixing_a_file_alone_keeps_the_noqa_that_others_explain() {
    let dir = TempDir::new().unwrap();
    let content = "# noqa-next-line: ORG020\n".to_string() + &note("1", "b");
    fs::write(dir.path().join("a.org"), note("1", "a")).unwrap();
    fs::write(dir.path().join("b.org"), &content).unwrap();

    let together = run_linter_in(dir.path(), &["--select", "ORG014,ORG020", "."]);
    run_linter_in(dir.path(), &["--fix", "b.org"]);

    assert_eq!(
        (
            stdout_of(&together),
            fs::read_to_string(dir.path().join("b.org")).unwrap()
        ),
        (String::new(), content)
    );
}

#[test]
fn id_links_are_checked_when_a_directory_is_linted() {
    let dir = TempDir::new().unwrap();
    fs::create_dir(dir.path().join("archive")).unwrap();
    fs::write(
        dir.path().join(".org-linter.toml"),
        "enable = [\"ORG031\"]\nignore = [\"ORG008\", \"ORG010\", \"ORG020\"]\nexclude = [\"archive\"]\n",
    )
    .unwrap();
    fs::write(dir.path().join("archive/old.org"), note("2", "old")).unwrap();
    fs::write(
        dir.path().join("a.org"),
        note("1", "[[id:1]] [[id:2]] [[id:3]] [[id:4]]"),
    )
    .unwrap();
    fs::write(dir.path().join("a.org_archive"), note("4", "done")).unwrap();

    let directory = run_linter_in(dir.path(), &["."]);
    let directory_and_file = run_linter_in(dir.path(), &[".", "archive/old.org"]);
    let file_alone = run_linter_in(dir.path(), &["a.org"]);

    let expected = format!(
        "{}:5: [ORG031] Link to an unknown ID: 3\n",
        native_path("./a.org")
    );
    assert_eq!(
        [&directory, &directory_and_file, &file_alone].map(stdout_of),
        [expected.clone(), expected, String::new()]
    );
}

#[test]
fn id_links_are_not_checked_when_a_note_cannot_be_read() {
    let dir = TempDir::new().unwrap();
    fs::create_dir(dir.path().join("archive")).unwrap();
    fs::write(
        dir.path().join(".org-linter.toml"),
        "exclude = [\"archive\"]\n",
    )
    .unwrap();
    fs::write(dir.path().join("a.org"), note("1", "[[id:2]]")).unwrap();
    fs::write(dir.path().join("archive/latin1.org"), b"\xe9\n").unwrap();

    let output = run_linter_in(dir.path(), &["--check", "--select", "ORG031", "."]);

    let expected_warning = format!(
        "warning: ORG031 cannot check links to IDs: {}: stream did not contain valid UTF-8\n",
        native_path("./archive/latin1.org")
    );
    assert_eq!(
        (output.status.code(), stdout_of(&output), stderr_of(&output)),
        (Some(0), String::new(), expected_warning)
    );
}

#[cfg(unix)]
#[test]
fn id_links_are_not_checked_when_a_directory_hides_notes() {
    let dir = TempDir::new().unwrap();
    fs::create_dir(dir.path().join("archive")).unwrap();
    fs::write(
        dir.path().join(".org-linter.toml"),
        "exclude = [\"archive\"]\n",
    )
    .unwrap();
    fs::write(dir.path().join("a.org"), note("1", "[[id:2]]")).unwrap();
    std::os::unix::fs::symlink("missing.org", dir.path().join("archive/lost.org")).unwrap();

    let output = run_linter_in(dir.path(), &["--select", "ORG031", "."]);

    assert_eq!(
        (
            stdout_of(&output),
            stderr_of(&output).starts_with("warning: ORG031 cannot check links to IDs: ")
        ),
        (String::new(), true)
    );
}

#[test]
fn fix_reports_where_the_ids_are_once_fixed() {
    let dir = TempDir::new().unwrap();
    let with_blank_lines = "Text\n\n\n\n\n* H\n:PROPERTIES:\n:ID: 1\n:END:\n";
    fs::write(dir.path().join("a.org"), with_blank_lines).unwrap();
    fs::write(dir.path().join("b.org"), note("1", "b")).unwrap();

    let output = run_linter_in(
        dir.path(),
        &["--fix", "--select", "ORG004,ORG020", "a.org", "b.org"],
    );

    let fixed_content = fs::read_to_string(dir.path().join("a.org")).unwrap();
    let id_line_no = 1 + fixed_content
        .lines()
        .position(|line| line == ":ID: 1")
        .unwrap();
    let expected_ending =
        format!("b.org:2: [ORG020] Duplicate ID: 1 (first in a.org, line {id_line_no})\n");
    assert_eq!(
        (
            fixed_content == with_blank_lines,
            stdout_of(&output).ends_with(&expected_ending)
        ),
        (false, true)
    );
}

#[test]
fn list_rules_shows_every_rule() {
    let output = run_linter(&["--list-rules"]);

    let rule_ids: Vec<String> = stdout_of(&output)
        .lines()
        .skip(2)
        .map(|line| line.split_whitespace().next().unwrap().to_string())
        .collect();
    let expected: Vec<String> = (1..=31).map(|number| format!("ORG{number:03}")).collect();
    assert_eq!(rule_ids, expected);
}

#[test]
fn modes_are_mutually_exclusive() {
    let modes = ["--check", "--fix", "--diff", "--add-noqa", "--stats"];

    for (mode_idx, mode) in modes.iter().enumerate() {
        for other_mode in &modes[mode_idx + 1..] {
            let output = run_linter(&[mode, other_mode, "notes.org"]);

            let is_conflict = stderr_of(&output).contains("cannot be used with");
            assert_eq!(
                (output.status.code(), is_conflict),
                (Some(2), true),
                "{mode} {other_mode}"
            );
        }
    }
}

#[test]
fn diff_shows_the_fixes_without_applying_them() {
    let dir = TempDir::new().unwrap();
    let contents = ["* A  \n\ntext\n** B\n", "* Clean\n", "* C\n\n|a|b|\n"];
    let paths = ["a.org", "clean.org", "my notes.org"].map(|name| dir.path().join(name));
    for (path, content) in paths.iter().zip(contents) {
        fs::write(path, content).unwrap();
    }

    let output = run_linter_in(
        dir.path(),
        &["--diff", "a.org", "my notes.org", "clean.org"],
    );

    // The heading of ORG006, which has no fix, is not told about: it would not
    // be part of a patch.
    let expected = "--- a.org\n+++ a.org\n\
                    @@ -1,4 +1,4 @@\n-* A  \n+* A\n \n text\n ** B\n\
                    --- my notes.org\t\n+++ my notes.org\t\n\
                    @@ -1,3 +1,3 @@\n * C\n \n-|a|b|\n+| a | b |\n";
    assert_eq!(
        (
            output.status.code(),
            stdout_of(&output),
            stderr_of(&output),
            paths.map(|path| fs::read_to_string(path).unwrap())
        ),
        (
            Some(1),
            expected.to_string(),
            String::new(),
            contents.map(str::to_string)
        )
    );
}

#[test]
fn diff_succeeds_when_nothing_can_be_fixed() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("notes.org"), "* A\n\ntext\n** B\n").unwrap();

    let output = run_linter_in(dir.path(), &["--diff", "notes.org"]);

    assert_eq!(
        (output.status.code(), stdout_of(&output)),
        (Some(0), String::new())
    );
}

#[test]
fn diff_leaves_out_mixed_line_endings_that_fix_would_keep() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("notes.org"), "* A\r\n\ntext\r\n").unwrap();

    let output = run_linter_in(dir.path(), &["--diff", "notes.org"]);

    assert_eq!(
        (output.status.code(), stdout_of(&output)),
        (Some(0), String::new())
    );
}

#[test]
fn diff_goes_on_after_a_file_that_cannot_be_read() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("binary.org"), [0xFF, 0xFE]).unwrap();
    fs::write(dir.path().join("notes.org"), "* A \n").unwrap();

    let output = run_linter_in(dir.path(), &["--diff", "binary.org", "notes.org"]);

    assert_eq!(
        (output.status.code(), stdout_of(&output)),
        (
            Some(2),
            "--- notes.org\n+++ notes.org\n@@ -1 +1 @@\n-* A \n+* A\n".to_string()
        )
    );
}

#[test]
fn diff_shows_the_titles_that_fix_would_fetch() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/page", listener.local_addr().unwrap());
    thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        answer_with_title(stream);
    });
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("notes.org"), format!("* H\n\n{url}\n")).unwrap();

    let output = run_linter_in(dir.path(), &["--diff", "--fetch-titles", "notes.org"]);

    assert_eq!(
        stdout_of(&output),
        format!(
            "--- notes.org\n+++ notes.org\n\
             @@ -1,3 +1,3 @@\n * H\n \n-{url}\n+[[{url}][My page]]\n"
        )
    );
}
