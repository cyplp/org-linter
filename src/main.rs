use clap::Parser;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process;

use org_linter::{
    config::{discover, Config, ConfigError},
    linter::{add_noqa_to_file, check_file, fix_file, LintOptions},
    rules::{all_rules, RuleSettings},
    walker::collect_org_files,
};

/// Exit status for invalid invocations, distinct from `1` (violations found).
const USAGE_ERROR_EXIT_CODE: i32 = 2;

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
    #[arg(long, conflicts_with_all = ["fix", "add_noqa", "stats"])]
    check: bool,

    /// Fix trivially auto-fixable violations in place
    #[arg(long, conflicts_with_all = ["check", "add_noqa", "stats"])]
    fix: bool,

    /// Add # noqa comments on violating lines for the selected rules
    #[arg(long, conflicts_with_all = ["check", "fix", "stats"])]
    add_noqa: bool,

    /// Print an org-mode table of violation counts per rule
    #[arg(long, conflicts_with_all = ["check", "fix", "add_noqa"])]
    stats: bool,

    /// Only process these rule IDs, comma-separated (default: all rules)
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

    /// With --fix, do not fetch page titles for bare URLs (ORG013): use the domain
    #[arg(long, requires = "fix")]
    no_network: bool,
}

fn main() {
    let cli = Cli::parse();

    if cli.list_rules {
        print_rules();
        return;
    }

    // A mistyped path must not look like a clean run, especially in CI.
    let missing_paths: Vec<&PathBuf> = cli.paths.iter().filter(|path| !path.exists()).collect();
    if !missing_paths.is_empty() {
        for missing_path in missing_paths {
            eprintln!("{}: no such file or directory", missing_path.display());
        }
        process::exit(USAGE_ERROR_EXIT_CODE);
    }

    let files: Vec<PathBuf> = cli
        .paths
        .iter()
        .flat_map(|dir_path| collect_org_files(dir_path))
        .collect();

    if files.is_empty() {
        eprintln!("No .org files found.");
        process::exit(0);
    }

    let config = load_config(cli.config.as_deref()).unwrap_or_else(|err| {
        eprintln!("{err}");
        process::exit(USAGE_ERROR_EXIT_CODE);
    });
    let options = lint_options(&cli, &config);

    let unknown_ids = options.unknown_rule_ids();
    if !unknown_ids.is_empty() {
        eprintln!(
            "unknown rule ID(s): {} (see --list-rules)",
            unknown_ids.join(", ")
        );
        process::exit(USAGE_ERROR_EXIT_CODE);
    }

    if cli.fix {
        let unfixable_ids = options.selected_unfixable_rule_ids();
        if !unfixable_ids.is_empty() {
            eprintln!(
                "warning: cannot fix automatically: {}",
                unfixable_ids.join(", ")
            );
        }
    }

    if cli.add_noqa {
        run_add_noqa(&files, &options);
    } else if cli.fix {
        run_fix(&files, &options);
    } else if cli.stats {
        run_stats(&files, &options);
    } else {
        let has_violations = run_check(&files, &options);
        if cli.check && has_violations {
            process::exit(1);
        }
    }
}

/// The configuration given with `--config`, else the one found from the
/// current directory, else the defaults.
fn load_config(explicit_path: Option<&Path>) -> Result<Config, ConfigError> {
    let config_path = match explicit_path {
        Some(path) => Some(path.to_path_buf()),
        None => std::env::current_dir().ok().and_then(|dir| discover(&dir)),
    };
    config_path.map_or_else(|| Ok(Config::default()), |path| Config::load(&path))
}

/// Command-line options complete the configuration file: ignored rules add
/// up, and `--no-network` applies on top of the file's settings.
fn lint_options(cli: &Cli, config: &Config) -> LintOptions {
    let base_settings = RuleSettings {
        is_offline: cli.no_network,
        ..RuleSettings::default()
    };
    LintOptions {
        selected: cli.select.clone(),
        ignored: config.ignore.iter().chain(&cli.ignore).cloned().collect(),
        settings: config.apply_to(base_settings),
    }
}

fn run_check(files: &[PathBuf], options: &LintOptions) -> bool {
    let mut has_violations = false;
    for path in files {
        match check_file(path, options) {
            Ok(result) => {
                result.print();
                if !result.is_clean() {
                    has_violations = true;
                }
            }
            Err(err) => {
                eprintln!("{}: error reading file: {err}", path.display());
                has_violations = true;
            }
        }
    }
    has_violations
}

fn run_fix(files: &[PathBuf], options: &LintOptions) {
    for path in files {
        match fix_file(path, options) {
            Ok(0) => {}
            Ok(fix_count) => println!("{}: fixed {fix_count} issue(s)", path.display()),
            Err(err) => eprintln!("{}: error: {err}", path.display()),
        }
    }
}

fn run_add_noqa(files: &[PathBuf], options: &LintOptions) {
    for path in files {
        match add_noqa_to_file(path, options) {
            Ok(0) => {}
            Ok(noqa_count) => println!("{}: added {noqa_count} noqa comment(s)", path.display()),
            Err(err) => eprintln!("{}: error: {err}", path.display()),
        }
    }
}

fn run_stats(files: &[PathBuf], options: &LintOptions) {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for path in files {
        match check_file(path, options) {
            Ok(result) => {
                for violation in result.violations {
                    *counts.entry(violation.rule).or_insert(0) += 1;
                }
            }
            Err(err) => eprintln!("{}: error reading file: {err}", path.display()),
        }
    }
    print_org_stats_table(&counts);
}

fn print_org_stats_table(counts: &HashMap<String, usize>) {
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
    println!("| {} | {} |", header_rule, header_count);
    println!(
        "|{}+{}|",
        "-".repeat(rule_col_width + 2),
        "-".repeat(count_col_width + 2)
    );

    for (rule, count) in &rows {
        let cell_rule = format!("{:<width$}", rule, width = rule_col_width);
        let cell_count = format!("{:>width$}", count, width = count_col_width);
        println!("| {} | {} |", cell_rule, cell_count);
    }
}

fn print_rules() {
    println!("{:<8} Description", "ID");
    println!("{}", "-".repeat(60));
    for rule in all_rules(&RuleSettings::default()) {
        println!("{:<8} {}", rule.id(), rule.description());
    }
}
