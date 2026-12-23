use clap::Parser;
use std::collections::HashMap;
use std::fmt::Display;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process;
use std::sync::Arc;
use std::time::Duration;

use org_linter::{
    config::{discover, Config, ConfigError},
    exclusion::ExcludedPaths,
    linter::{
        add_noqa_to_file, check_file, diff_file, fix_file, prefetch_titles, FileError, LintOptions,
    },
    note_index::NoteIndex,
    output::QuietWhenClosed,
    rules::{
        all_rules, OfflineTitleResolver, Rule, RulePorts, RuleSettings, TitleResolver,
        DUPLICATE_IDENTIFIERS_ID, IDENTIFIER_LINKS_ID,
    },
    title_resolver::{HttpTitleResolver, DEFAULT_TITLE_TIMEOUT},
    violation::Violation,
    walker::{collect_link_targets, collect_org_files},
};

/// Exit status when `--check` finds violations, `--fix` leaves some, or `--diff`
/// shows how to fix some.
const VIOLATIONS_EXIT_CODE: i32 = 1;

/// Exit status when the command cannot do all that was asked (invalid
/// invocation, file or directory that cannot be read or written, output
/// that cannot be written), distinct from `1` (violations found).
const ERROR_EXIT_CODE: i32 = 2;

/// `eprintln!` that never panics.
///
/// With `2>&1 | head`, stderr is closed too once `head` exits. A message
/// that cannot be shown has nowhere else to go, and must not stop the run.
macro_rules! print_stderr {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stderr(), $($arg)*);
    }};
}

/// What a run met, besides its output, that decides its exit status.
#[derive(Default)]
struct RunStatus {
    has_violations: bool,
    has_errors: bool,
}

impl RunStatus {
    /// Report on stderr what could not be processed. The run goes on with
    /// the other files, but ends with an error status.
    fn report_error(&mut self, message: impl Display) {
        print_stderr!("{message}");
        self.has_errors = true;
    }

    fn report_file_error(&mut self, path: &Path, error: &FileError) {
        self.report_error(format_args!("{}: {error}", path.display()));
    }

    /// Errors prevail over violations: the violations of a file that could
    /// not be read are unknown, and a file that could not be fixed must not
    /// pass for a fixed one.
    fn exit_code(&self, must_fail_on_violations: bool) -> i32 {
        if self.has_errors {
            ERROR_EXIT_CODE
        } else if must_fail_on_violations && self.has_violations {
            VIOLATIONS_EXIT_CODE
        } else {
            0
        }
    }
}

#[derive(Parser)]
#[command(
    name = "org-linter",
    about = "A markdownlint-style linter for org-mode files",
    version
)]
struct Cli {
    /// Files or directories to lint
    #[arg(required_unless_present = "list_rules")]
    paths: Vec<PathBuf>,

    /// Check files and exit with error if violations are found
    #[arg(long, conflicts_with_all = ["fix", "diff", "add_noqa", "stats"])]
    check: bool,

    /// Fix auto-fixable violations in place, and exit with error if others remain
    #[arg(long, group = "fixes", conflicts_with_all = ["check", "add_noqa", "stats"])]
    fix: bool,

    /// Show what --fix would change, without changing it, and exit with error
    /// if there is something to fix
    #[arg(long, group = "fixes", conflicts_with_all = ["check", "add_noqa", "stats"])]
    diff: bool,

    /// Add # noqa comments that silence the violations of the selected rules
    #[arg(long, conflicts_with_all = ["check", "fix", "diff", "stats"])]
    add_noqa: bool,

    /// Print an org-mode table of violation counts per rule
    #[arg(long, conflicts_with_all = ["check", "fix", "diff", "add_noqa"])]
    stats: bool,

    /// Only process these rule IDs, comma-separated (default: those enabled by default or by the config)
    #[arg(long, value_delimiter = ',')]
    select: Vec<String>,

    /// Never process these rule IDs, comma-separated (added to the config's)
    #[arg(long, value_delimiter = ',')]
    ignore: Vec<String>,

    /// Configuration file (default: closest .org-linter.toml from the current directory up)
    #[arg(long, value_name = "PATH")]
    config: Option<PathBuf>,

    /// Show rule descriptions
    #[arg(long)]
    list_rules: bool,

    /// With --fix or --diff, describe the links made from bare URLs (ORG013) by the
    /// title of their page, fetched over the network, instead of their domain
    #[arg(long, requires = "fixes")]
    fetch_titles: bool,
}

fn main() {
    let cli = Cli::parse();

    // Violations are the result of the command: they go to stdout so they
    // can be piped, stderr being kept for errors. When the reader stops
    // early (`| head`), the rest of the output is dropped but the run goes
    // on: files still get fixed, and the exit status still reports
    // violations.
    let mut out = QuietWhenClosed::new(io::stdout());
    let exit_code = run(&cli, &mut out).unwrap_or_else(|err| {
        print_stderr!("cannot write output: {err}");
        ERROR_EXIT_CODE
    });
    process::exit(exit_code);
}

/// Run the command and return its exit status.
fn run(cli: &Cli, out: &mut impl Write) -> io::Result<i32> {
    if cli.list_rules {
        let rules = all_rules(&RuleSettings::default(), RulePorts::default());
        print_rules(rules, out)?;
        return Ok(0);
    }

    // A mistyped path must not look like a clean run, especially in CI.
    let missing_paths: Vec<&PathBuf> = cli.paths.iter().filter(|path| !path.exists()).collect();
    if !missing_paths.is_empty() {
        for missing_path in missing_paths {
            print_stderr!("{}: no such file or directory", missing_path.display());
        }
        return Ok(ERROR_EXIT_CODE);
    }

    // Checked even when there is nothing to lint: a typo in a CI job must not
    // wait for the first .org file to show up.
    let (config, root) = match load_config(cli.config.as_deref()) {
        Ok(config) => config,
        Err(err) => {
            print_stderr!("{err}");
            return Ok(ERROR_EXIT_CODE);
        }
    };
    let mut options = lint_options(cli, &config);
    let excluded = match ExcludedPaths::new(&root, &config.exclude) {
        Ok(excluded) => excluded,
        Err(err) => {
            print_stderr!("{err}");
            return Ok(ERROR_EXIT_CODE);
        }
    };

    let unknown_ids = options.unknown_rule_ids();
    if !unknown_ids.is_empty() {
        print_stderr!(
            "unknown rule ID(s): {} (see --list-rules)",
            unknown_ids.join(", ")
        );
        return Ok(ERROR_EXIT_CODE);
    }

    if cli.fix || cli.diff {
        let unfixable_ids = options.selected_unfixable_rule_ids();
        if !unfixable_ids.is_empty() {
            print_stderr!(
                "warning: cannot fix automatically: {}",
                unfixable_ids.join(", ")
            );
        }
    }

    let must_fail_on_violations = cli.check || cli.fix || cli.diff;
    let mut status = RunStatus::default();
    let files = collect_files(&cli.paths, &excluded, &mut status);

    if files.is_empty() {
        print_stderr!("No .org files found.");
        return Ok(status.exit_code(must_fail_on_violations));
    }

    if cli.fetch_titles {
        prefetch_titles(&files, &options);
    }

    // Before the IDs are read, as for `--fix`: both must make the same fixes.
    if cli.diff {
        run_diff(&files, &options, out, &mut status)?;
        return Ok(status.exit_code(must_fail_on_violations));
    }

    // Files are all fixed before the IDs are read, and only then reported:
    // fixing a file moves the IDs that the violations of another tell about.
    let mut fix_results = vec![];
    if cli.fix {
        fix_results = files.iter().map(|path| fix_file(path, &options)).collect();
    }
    options.note_index = Arc::new(note_index(&cli.paths, &files, &options));

    if cli.add_noqa {
        run_add_noqa(&files, &options, out, &mut status)?;
    } else if cli.fix {
        report_fixes(&files, fix_results, &options, out, &mut status)?;
    } else if cli.stats {
        run_stats(&files, &options, out, &mut status)?;
    } else {
        run_check(&files, &options, out, &mut status)?;
    }
    Ok(status.exit_code(must_fail_on_violations))
}

/// The files to lint under `paths`. What cannot be looked into is reported:
/// the files it holds are missing from the run.
fn collect_files(
    paths: &[PathBuf],
    excluded: &ExcludedPaths,
    status: &mut RunStatus,
) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for found in collect_org_files(paths, excluded) {
        match found {
            Ok(file_path) => files.push(file_path),
            Err(walk_error) => status.report_error(walk_error),
        }
    }
    files
}

/// The IDs of `files`, read beforehand for the rules that compare files.
///
/// Links are only known to be broken when a directory is linted: a file given
/// alone, as by a pre-commit hook, may link to any other note. They may also
/// lead to an excluded note, or to an archive.
fn note_index(paths: &[PathBuf], files: &[PathBuf], options: &LintOptions) -> NoteIndex {
    let compares_files = [DUPLICATE_IDENTIFIERS_ID, IDENTIFIER_LINKS_ID]
        .iter()
        .any(|rule_id| options.has_enabled_rule(rule_id));
    if !compares_files {
        return NoteIndex::default();
    }

    let mut index = NoteIndex::of_files(files);
    let checks_links = options.has_enabled_rule(IDENTIFIER_LINKS_ID);
    if !checks_links || !paths.iter().any(|path| path.is_dir()) {
        return index;
    }

    // What cannot be read may hold the missing targets.
    let all_notes: Result<Vec<PathBuf>, _> = collect_link_targets(paths).into_iter().collect();
    let unread_note = match all_notes {
        Ok(all_notes) => index
            .complete_with(&all_notes)
            .err()
            .map(|err| err.to_string()),
        Err(walk_error) => Some(walk_error.to_string()),
    };
    if let Some(unread_note) = unread_note {
        print_stderr!("warning: {IDENTIFIER_LINKS_ID} cannot check links to IDs: {unread_note}");
    }
    index
}

/// The configuration given with `--config`, else the one found from the
/// current directory, else the defaults, with the directory its paths start
/// from. A discovered file belongs to the project it is in. One given with
/// `--config` may be shared: it applies to the current directory.
fn load_config(explicit_path: Option<&Path>) -> Result<(Config, PathBuf), ConfigError> {
    let current_dir = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    if let Some(path) = explicit_path {
        return Ok((Config::load(path)?, current_dir));
    }

    let Some(path) = discover(&current_dir) else {
        return Ok((Config::default(), current_dir));
    };
    let config = Config::load(&path)?;
    let project_dir = path.parent().map_or(current_dir, Path::to_path_buf);
    Ok((config, project_dir))
}

/// Command-line options complete the configuration file: ignored rules add
/// up.
fn lint_options(cli: &Cli, config: &Config) -> LintOptions {
    LintOptions {
        selected: cli.select.clone(),
        enabled: config.enable.clone(),
        ignored: config.ignore.iter().chain(&cli.ignore).cloned().collect(),
        settings: config.apply_to(RuleSettings::default()),
        title_resolver: title_resolver(cli, config),
        ..LintOptions::default()
    }
}

/// The network access of the run, chosen here only: the rules do not know
/// where the titles come from.
///
/// Fetching a page tells its host, or a private network, what is in the notes.
/// Only an option of the command line allows it: a configuration file may come
/// with a project that the user has just downloaded.
fn title_resolver(cli: &Cli, config: &Config) -> Arc<dyn TitleResolver> {
    if !cli.fetch_titles {
        return Arc::new(OfflineTitleResolver);
    }

    let timeout = config
        .bare_url
        .timeout_secs
        .map_or(DEFAULT_TITLE_TIMEOUT, Duration::from_secs);
    Arc::new(HttpTitleResolver::new(timeout))
}

/// A violation in the GNU error format, which editors recognize: Emacs makes
/// it a link to the line in `M-x compile`. That format requires a line, so a
/// violation of the whole file points to the first one.
fn format_violation(path: &str, violation: &Violation) -> String {
    let line_no = violation.line.unwrap_or(1);
    format!(
        "{path}:{line_no}: [{}] {}",
        violation.rule, violation.message
    )
}

fn run_check(
    files: &[PathBuf],
    options: &LintOptions,
    out: &mut impl Write,
    status: &mut RunStatus,
) -> io::Result<()> {
    for path in files {
        report_violations(path, options, out, status)?;
    }
    Ok(())
}

fn report_violations(
    path: &Path,
    options: &LintOptions,
    out: &mut impl Write,
    status: &mut RunStatus,
) -> io::Result<()> {
    match check_file(path, options) {
        Ok(result) => {
            for violation in &result.violations {
                writeln!(out, "{}", format_violation(&result.path, violation))?;
            }

            if !result.is_clean() {
                status.has_violations = true;
            }
        }
        Err(err) => status.report_file_error(path, &err),
    }
    Ok(())
}

/// Fix the files, then report what is left: a run that ends well leaves
/// nothing for `--check` to find.
fn report_fixes(
    files: &[PathBuf],
    fix_results: Vec<Result<usize, FileError>>,
    options: &LintOptions,
    out: &mut impl Write,
    status: &mut RunStatus,
) -> io::Result<()> {
    for (path, fix_result) in files.iter().zip(fix_results) {
        match fix_result {
            Ok(fix_count) => {
                if fix_count > 0 {
                    writeln!(out, "{}: fixed {fix_count} issue(s)", path.display())?;
                }

                report_violations(path, options, out, status)?;
            }
            Err(err) => status.report_file_error(path, &err),
        }
    }
    Ok(())
}

/// Only the changes go to stdout, for the output to be a patch.
fn run_diff(
    files: &[PathBuf],
    options: &LintOptions,
    out: &mut impl Write,
    status: &mut RunStatus,
) -> io::Result<()> {
    for path in files {
        match diff_file(path, options) {
            Ok(patch) => {
                write!(out, "{patch}")?;
                status.has_violations |= !patch.is_empty();
            }
            Err(err) => status.report_file_error(path, &err),
        }
    }
    Ok(())
}

fn run_add_noqa(
    files: &[PathBuf],
    options: &LintOptions,
    out: &mut impl Write,
    status: &mut RunStatus,
) -> io::Result<()> {
    for path in files {
        match add_noqa_to_file(path, options) {
            Ok(0) => {}
            Ok(noqa_count) => writeln!(
                out,
                "{}: added {noqa_count} noqa comment(s)",
                path.display()
            )?,
            Err(err) => status.report_file_error(path, &err),
        }
    }
    Ok(())
}

fn run_stats(
    files: &[PathBuf],
    options: &LintOptions,
    out: &mut impl Write,
    status: &mut RunStatus,
) -> io::Result<()> {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for path in files {
        match check_file(path, options) {
            Ok(result) => {
                for violation in result.violations {
                    *counts.entry(violation.rule).or_insert(0) += 1;
                }
            }
            Err(err) => status.report_file_error(path, &err),
        }
    }
    print_org_stats_table(&counts, out)
}

fn print_org_stats_table(counts: &HashMap<String, usize>, out: &mut impl Write) -> io::Result<()> {
    let mut rows: Vec<(&str, usize)> = counts
        .iter()
        .map(|(rule, &count)| (rule.as_str(), count))
        .collect();
    rows.sort_by(|(rule_a, count_a), (rule_b, count_b)| {
        count_b.cmp(count_a).then(rule_a.cmp(rule_b))
    });

    let rule_col_width = rows
        .iter()
        .map(|(rule, _)| rule.len())
        .max()
        .unwrap_or(0)
        .max("Rule".len());

    let count_col_width = rows
        .iter()
        .map(|(_, count)| count.to_string().len())
        .max()
        .unwrap_or(0)
        .max("Occurrences".len());

    let header_rule = format!("{:<width$}", "Rule", width = rule_col_width);
    let header_count = format!("{:>width$}", "Occurrences", width = count_col_width);
    writeln!(out, "| {} | {} |", header_rule, header_count)?;
    writeln!(
        out,
        "|{}+{}|",
        "-".repeat(rule_col_width + 2),
        "-".repeat(count_col_width + 2)
    )?;

    for (rule, count) in &rows {
        let cell_rule = format!("{:<width$}", rule, width = rule_col_width);
        let cell_count = format!("{:>width$}", count, width = count_col_width);
        writeln!(out, "| {} | {} |", cell_rule, cell_count)?;
    }
    Ok(())
}

fn print_rules(mut rules: Vec<Box<dyn Rule>>, out: &mut impl Write) -> io::Result<()> {
    writeln!(out, "{:<8} Description", "ID")?;
    writeln!(out, "{}", "-".repeat(60))?;
    // ORG014 comes last in the registry, since it audits the others.
    rules.sort_by(|rule_a, rule_b| rule_a.id().cmp(rule_b.id()));

    for rule in rules {
        let note = if rule.is_enabled_by_default() {
            ""
        } else {
            " (disabled by default)"
        };
        writeln!(out, "{:<8} {}{note}", rule.id(), rule.description())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use org_linter::document::Document;

    struct NamedRule {
        id: &'static str,
        is_enabled_by_default: bool,
    }

    impl Rule for NamedRule {
        fn id(&self) -> &str {
            self.id
        }
        fn description(&self) -> &str {
            "Some style"
        }
        fn check(&self, _doc: &Document) -> Vec<Violation> {
            vec![]
        }
        fn is_enabled_by_default(&self) -> bool {
            self.is_enabled_by_default
        }
    }

    #[test]
    fn list_of_rules_tells_which_are_disabled_by_default() {
        let rules: Vec<Box<dyn Rule>> = vec![
            Box::new(NamedRule {
                id: "ORG902",
                is_enabled_by_default: false,
            }),
            Box::new(NamedRule {
                id: "ORG901",
                is_enabled_by_default: true,
            }),
        ];

        let mut out = Vec::new();
        print_rules(rules, &mut out).unwrap();

        let expected = format!(
            "ID       Description\n{}\nORG901   Some style\nORG902   Some style (disabled by default)\n",
            "-".repeat(60)
        );
        assert_eq!(String::from_utf8(out).unwrap(), expected);
    }
}
