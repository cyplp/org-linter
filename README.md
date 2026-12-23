# org-linter

A [markdownlint](https://github.com/DavidAnson/markdownlint)-style linter for
[Org mode](https://orgmode.org/) files, written in Rust.

It checks `.org` files against a set of style rules, can automatically fix
the trivial ones, and lets you silence rules locally with `# noqa` comments.

The [changelog](CHANGELOG.md) lists what changes between versions.

## Installation

Requires Rust 1.88 or later.

From [crates.io](https://crates.io/crates/org-linter):

```bash
cargo install org-linter
```

From source:

```bash
git clone https://github.com/cyplp/org-linter.git
cd org-linter
cargo install --path .
```

Or build without installing:

```bash
cargo build --release
./target/release/org-linter --help
```

## Usage

```bash
org-linter [OPTIONS] <PATHS>...
```

`PATHS` can be files or directories. A file is linted whatever its extension.
Directories are walked recursively, in alphabetical order, and only their
`.org` files are linted. A file reached several ways is linted once. Symbolic
links are followed, except broken links to files other than `.org` ones and
links back to a parent directory, which are skipped since no Org file can be
behind them.

| Option               | Description                                                       |
|----------------------|-------------------------------------------------------------------|
| *(none)*             | Report violations                                                 |
| `--check`            | Report violations and exit with status `1` if any are found       |
| `--fix`              | Fix violations in place, then report like `--check` what remains  |
| `--diff`             | Show what `--fix` would change, without changing it               |
| `--add-noqa`         | Add `# noqa` comments that silence the violations                 |
| `--stats`            | Print an Org table of violation counts per rule                   |
| `--select <IDS>`     | Only process these rule IDs, comma-separated                      |
| `--ignore <IDS>`     | Never process these rule IDs, comma-separated                     |
| `--config <PATH>`    | Use this configuration file (see [Configuration](#configuration)) |
| `--list-rules`       | List every rule, and tell which are disabled by default           |
| `--fetch-titles`     | With `--fix` or `--diff`, describe bare URLs by their page title  |
| `-h`, `--help`       | Print help                                                        |
| `-V`, `--version`    | Print version                                                     |

`--check`, `--fix`, `--diff`, `--add-noqa` and `--stats` are mutually exclusive.

### Exit status

| Status | Meaning                                                                                  |
|--------|------------------------------------------------------------------------------------------|
| `0`    | Success, or violations reported without `--check` or `--fix`                             |
| `1`    | `--check` found violations, `--fix` could not fix them all, or `--diff` has some to fix  |
| `2`    | Error, reported on stderr                                                                |

An invalid option or configuration, or a path that does not exist, stops
org-linter before it reads any file. A file or directory that cannot be
read, or a fixed file that cannot be written back, does not: the other
files are still processed, but the status is `2` even when violations
were found, since those of the file in error are unknown.

`--fix` and `--add-noqa` write a new file, then put it in place of the
original: a full disk or a killed process does not truncate your notes.
Files with several hard links, or in a directory you cannot write to, are
overwritten in place, without this protection.

## Configuration

org-linter reads `.org-linter.toml` from the current directory, or from the
closest parent directory that has one. `--config <PATH>` uses another file.
Every setting is optional:

```toml
# Rules run besides those enabled by default (--list-rules tells which are not).
# With --select, only the rules it names run.
enable = ["ORG028"]

# Rules never run, even if enabled (the --ignore option adds to this list)
ignore = ["ORG007"]

# Paths skipped when walking directories
exclude = ["archive/**", "node_modules", "*.generated.org"]

[ORG003]
tab_width = 4           # default: 8, like Org mode; tabs become spaces up to
                        # the next tab stop with --fix

[ORG004]
max_blank_lines = 2     # default: 1

[ORG005]
max_line_length = 100   # default: 120

[ORG012]
descriptive_links = false   # default: true, like org-link-descriptive

[ORG013]
timeout_secs = 5        # default: 3, for each page with --fetch-titles

[ORG028]
keyword_case = "upper"  # default: "lower"
```

`exclude` takes glob patterns, close to those of `.gitignore`. A pattern
without a slash matches at any depth, any other from the directory of
`.org-linter.toml` (or from the current one with `--config`). An excluded
directory is skipped with all that it holds. A file named on the command line
is always linted.

An unknown key or an unreadable file is an error (exit status `2`), so a typo
does not silently fall back to the defaults.

### Examples

Lint a whole notes directory:

```bash
org-linter ~/notes
```

```text
/home/me/notes/todo.org:12: [ORG002] Trailing whitespace
/home/me/notes/todo.org:40: [ORG005] Line is 134 characters (max 120)
```

This is the GNU error format: with `M-x compile` in Emacs, each violation is a
link to its line. A violation of the whole file, such as ORG010, points to
line 1.

Use it in CI or a pre-commit hook:

```bash
org-linter --check docs/
```

Fix what can be fixed, and fail if violations remain. Those that need a
decision, such as ORG005, are left to you:

```bash
org-linter --fix docs/
```

See what `--fix` would change, without touching the files. Violations that it
cannot fix are not shown: use `--check` for them.

```bash
org-linter --diff notes.org
```

```diff
--- notes.org
+++ notes.org
@@ -1,3 +1,3 @@
 * Tasks
 ** TODO Call Ann
-DEADLINE: <2026-12-24 Mon>
+DEADLINE: <2026-12-24 Thu>
```

The output is a patch. Save it, remove the hunks you do not want (from one `@@`
line to the next), then apply the others from the same directory. It must
contain the notes: `patch` refuses absolute paths, those with `..`, and files
that are symbolic links.

```bash
org-linter --diff docs/ > fixes.patch
patch -p0 < fixes.patch
```

Fix trailing spaces and tabs only:

```bash
org-linter --fix --select ORG002,ORG003 notes.org
```

Get an overview of the most frequent violations:

```bash
org-linter --stats ~/notes
```

```org
| Rule   | Occurrences |
|--------+-------------|
| ORG005 |          42 |
| ORG006 |          17 |
| ORG013 |           3 |
```

## Rules

| ID     | Description                                                               | Fixable |
|--------|---------------------------------------------------------------------------|:-------:|
| ORG001 | Heading levels should only increment by one level at a time               |         |
| ORG002 | No trailing spaces                                                        |    ✓    |
| ORG003 | No hard tab characters                                                    |    ✓    |
| ORG004 | No multiple consecutive blank lines                                       |    ✓    |
| ORG005 | Line length should not exceed the maximum (120 characters)                |         |
| ORG006 | Headings should be surrounded by blank lines                              |         |
| ORG007 | Only one top-level heading allowed per file                               |         |
| ORG008 | First content line should be a heading or `#+TITLE` directive             |         |
| ORG009 | Files should end with a single newline                                    |    ✓    |
| ORG010 | File must contain at least one heading                                    |         |
| ORG011 | Every heading below level 1 must have a parent heading                    |         |
| ORG012 | Table columns must have uniform width with at least one space of padding  |    ✓    |
| ORG013 | HTTP/HTTPS URLs must be wrapped in Org link markup                        |    ✓    |
| ORG014 | `# noqa` comments must name known rules, and silence a violation of each  |    ✓    |
| ORG015 | Blocks and drawers must be closed                                         |         |
| ORG016 | Planning must be on the line right after its heading                      |         |
| ORG017 | Property drawers must follow a heading or start the file                  |         |
| ORG018 | Timestamps must hold an existing date and time, and the right day name    |    ✓    |
| ORG019 | Markdown links, bold and code blocks must be written in Org syntax        |    ✓    |
| ORG020 | Each `ID` must be set only once, and each `CUSTOM_ID` once per file       |         |
| ORG021 | Links to a heading or a `CUSTOM_ID` of the file must lead to one          |         |
| ORG022 | Links to files must lead to an existing one                               |         |
| ORG023 | Each footnote must have a definition and a reference                      |         |
| ORG024 | Statistics cookies must match the tasks or checkboxes they count          |    ✓    |
| ORG025 | Source blocks must name their language                                    |         |
| ORG026 | Headings must have a title                                                |         |
| ORG027 | Headings under the same parent must have different titles                 |         |
| ORG028 | Keywords must all be in the same case (disabled by default)               |    ✓    |
| ORG029 | Items of a list must all have the same bullet (disabled by default)       |    ✓    |
| ORG030 | Headings must not end with punctuation (disabled by default)              |         |
| ORG031 | Links to an `ID` must lead to a note (disabled by default)                |         |

### ORG003 and the tabs it keeps

`--fix` leaves the tabs inside the value of a property (`:NOTE: a<TAB>b` or
`#+PROPERTY: NOTE a<TAB>b`), which Org returns as written: replacing them
would change the data. They are still reported. When they are intended,
silence them with a `# noqa-next-line: ORG003` above the heading, or above
the `#+PROPERTY` line.

It also leaves the tab right after the stars in `*<TAB>text`. Org reads this line
as text, and spaces would make it a heading.

### ORG005 and links

ORG005 measures a line as Emacs displays it: a link counts for its
description, or for its path if it has none. It also accepts a line whose
only excess is a single word, typically a long URL: with no space past the
limit, there is nowhere to break it.

### ORG012 and Emacs

ORG012 accepts tables aligned by Emacs (`C-c C-c`), whatever side their
cells are aligned on, and `--fix` aligns the cells it rewrites the way
Emacs does: columns that are mostly numbers to the right, `<l>`, `<c>`
and `<r>` cookies honored, empty columns one space wide.

A link counts for what Emacs displays of it: `[[https://x.org][x.org]]` is
five columns wide, so the table only looks aligned with links hidden. If you
set `org-link-descriptive` to `nil`, set `descriptive_links = false` in the
configuration to measure links as written.

### ORG013 and network access

ORG013 ignores URLs inside source, example, export, comment and verse
blocks, and in `<https://...>` links. Inside a line, it ignores what Org does
not read as text: `=verbatim=`, `~code~`, inline code (`src_sh{...}`,
`call_name(...)`), export snippets (`@@html:...@@`), macros (`{{{name(...)}}}`)
and LaTeX (`\url{...}`, `$...$`).
It also leaves keyword and property values alone, since they are raw
data, such as the address of a `#+SETUPFILE` or the `ROAM_REFS` of an
org-roam note. Only `#+CAPTION` is checked: `#+TITLE` is Org text too,
but exporters also copy it as written into metadata, such as the HTML
`<title>`, where a link would show its brackets.

`--fix` describes the link it makes from a bare URL by its domain, without using
the network. With `--fetch-titles`, it fetches each page once (3-second timeout,
up to 16 pages at a time) to use its `<title>` instead, and falls back to the
domain:

```bash
org-linter --fix --fetch-titles notes.org
```

This tells the hosts of these pages that you noted them, and also sends requests
to the private addresses your notes may hold. The configuration file cannot
enable it, since it may come with a project you have downloaded.

### ORG015 and code starting with a star

Org reads a block or a drawer without its end line as plain text, without a
warning. A heading ends them too, even inside a source block: a line of code
starting with `* ` cuts the block in two. ORG015 reports it; write `,* ` instead,
as Emacs does with `C-c '`. Until then, `--fix` leaves the lines up to
`#+END_SRC` untouched, since they are meant to be code.

### ORG018 and day names

Org reads an impossible date without a warning, and shifts it: February 30 is
March 2. ORG018 reports it, and leaves the correction to you. When only the name
of the day is wrong, `--fix` trusts the date, as Org does: check the date first if
you are not sure of it. English and French names are checked, others are
accepted as they are.

The values of properties are reported but not fixed, as for ORG003.

### ORG019 and Markdown

`--fix` converts links (`[text](https://example.com)`) and fenced code blocks,
which become `#+BEGIN_SRC`, or `#+BEGIN_EXAMPLE` without a language. It leaves to
you what has no sure equivalent: `**bold**`, images, links with a title or to an
anchor (`#section`), and fences that are not closed before the next heading.

ORG013 ignores the URLs of Markdown links, which ORG019 reports.

### ORG021 and internal links

ORG021 checks `[[#custom-id]]` and `[[*Title]]` links, ignoring case like Org. It
leaves the others alone: `[[text]]` may lead to any text, `[[id:...]]` to another
file. It reports nothing in a file with `#+INCLUDE`, since the included files may
hold the targets.

### ORG022 and missing files

ORG022 looks for files from the directory of the document, as Emacs does. It
does not check remote files (`/ssh:host:/path`), attachments, nor paths with an
environment variable. It also accepts a link right below `#+RESULTS:`: running the
source block creates the file again.

### ORG024 and statistics cookies

ORG024 counts as Emacs does, `COOKIE_DATA` property included. It leaves a cookie
alone when the right count is not certain:

- nothing to count, as in `* Part [1/2]`;
- both tasks and checkboxes below the heading, without `COOKIE_DATA` to choose;
- a child heading starting with a word in capitals, such as `NEXT`, that may be
  a TODO keyword of your Emacs configuration. Set the keywords in the file with
  `#+TODO:` to have them counted.

### ORG028 and case

ORG028 checks `#+KEYWORD:`, `#+BEGIN_X` and `#+END_X`, never what follows. In
`#+BEGIN_Theorem`, it leaves `Theorem` alone: it is the name of the LaTeX
environment, or of the HTML class, that the block is exported to.

Org inserts `#+RESULTS:` in uppercase above the results of a source block. With `keyword_case = "lower"`, set
`org-babel-results-keyword` to `"results"` in Emacs.

### ORG020, ORG031 and other files

ORG020 looks for an `ID` in all the files of the run, and reports it in each file
but the first. A file linted alone is only compared with itself.

ORG031 reports the `[[id:...]]` links that lead to no note. Enable it if you lint
the directory that holds all your notes: a link to a note outside of it would be
reported. It accepts links to the notes that `exclude` skips and to the
`.org_archive` files. It checks nothing when only files are given, as by a
pre-commit hook, nor when a note cannot be read, which a warning tells.

ORG014 never calls a `# noqa` of these two rules unused: it may be there for a run
on more files.

### org-roam notes

ORG008 accepts the property drawer that org-roam puts at the top of each
note, wherever Org reads it as the properties of the file: first in the
file, or right after a comment. A note usually has no heading, though,
which ORG010 reports. Ignore it with `--ignore ORG010`, or in the
configuration:

```toml
ignore = ["ORG010"]
```

## Suppressing violations

Disable rules for the next line with a comment on its own line:

```org
# noqa-next-line: ORG005
Some very long line that must stay as is ...
```

This is a real Org comment, so it does not show up in exports, headings or
tables. When the next line starts a table, a source block or a drawer, the
whole element is covered, since a comment cannot be placed inside them. So are
the keywords above it (`#+NAME:`, `#+CAPTION:`), when the comment comes before
them, and the `#+RESULTS:` of a source block. Above a heading, the comment also covers the planning line and the drawers right
below it (`:PROPERTIES:`, `:LOGBOOK:`), which Org requires to stay there.
Several `# noqa-next-line` comments in a row all apply to the line after them.

Disable rules from a given line to the end of the file with:

```org
# noqa: ORG005, ORG013
```

A file-level `# noqa` also silences violations that are not tied to a line
(e.g. ORG010).

A `# noqa: ...` comment at the end of a line disables rules for that line
only. Org treats it as text, so prefer `# noqa-next-line`.

ORG014 reports the rules that a `# noqa` names for nothing: those that do not
exist, most likely typos, and those with no violation there to silence, for
instance once the problem is fixed. `--fix` removes the latter, and leaves the
unknown ones to you. Source blocks are not checked: their `# noqa: E501` may be
meant for another linter.

`--add-noqa` inserts these comments for you, for the violations that
`--check` reports (except those of ORG014), which is handy to adopt the linter
on existing notes and fix violations progressively. It uses `# noqa-next-line`,
indented like the line it applies to, or like the text of the previous item when
that line continues a list: Org would otherwise end the list at the comment. For a
violation inside a table, a block, a drawer or the metadata of a heading, the
comment goes above the whole element, so that the file keeps its structure and
property values stay untouched. A violation tied to no line gets a
file-level `# noqa:` on the first line that is not blank: Org would no
longer read the property drawer of the file as such if a blank line
separated it from the comment.

## Development

```bash
cargo build          # build
cargo test           # run the test suite
cargo clippy         # lint
cargo check          # typecheck
cargo run -- --check path/to/file.org
```

### Test corpus

`tests/fixtures/` holds Org files like those people keep. Next to each
`<name>.org`, `<name>.check` is the expected report and `<name>.fixed` the
result of `--fix`. After a change of behavior, write them again and
review the diff:

```bash
cd tests/fixtures
cargo run -- --config empty.toml agenda.org > agenda.check
cp agenda.org /tmp/agenda.org
cargo run -- --config empty.toml --fix /tmp/agenda.org
cp /tmp/agenda.org agenda.fixed
```

`cargo test -- --ignored` compares the fixed tables with those Emacs aligns.

### Architecture

- `src/main.rs`: CLI entry point (clap).
- `src/lib.rs`: the library behind the command, with an example of its use.
- `src/config.rs`: reads `.org-linter.toml`.
- `src/linter.rs`: checks, fixes and `noqa` insertion for a single file.
- `src/file_locator.rs`: tells which files exist. Rules get it through the
  `FileLocator` trait.
- `src/file_writer.rs`: writes a file back without ever truncating it.
- `src/exclusion.rs`: tells which paths the configuration excludes.
- `src/walker.rs`: collects `.org` files from paths.
- `src/output.rs`: writes to stdout, even once its reader is gone (`| head`).
- `src/document.rs`: in-memory representation of a file.
- `src/line_kind.rs`: tells what each line is: heading, table row, code inside a
  block...
- `src/heading.rs`: reads the title of a heading, without its TODO keyword, tags...
- `src/identifiers.rs`: finds the `ID` and `CUSTOM_ID` of a document.
- `src/inline_markup.rs`: finds links, code, LaTeX... inside a line.
- `src/markdown.rs`: finds Markdown syntax, and converts it to Org.
- `src/noqa.rs`: parses `# noqa` comments.
- `src/note_index.rs`: knows the `ID` of every file of the run. Rules get it
  through the `IdentifierIndex` trait.
- `src/plain_list.rs`: finds the items of each plain list.
- `src/statistics.rs`: counts the tasks and checkboxes behind each statistics
  cookie.
- `src/timestamp.rs`: finds what is wrong with the timestamps of a line.
- `src/title_resolver.rs`: fetches page titles over HTTP. Only `main.rs` knows
  it: rules get it through the `TitleResolver` trait.
- `src/unified_diff.rs`: shows the changes between two versions of a file.
- `src/violation.rs`: a problem found by a rule, with its line.
- `src/rules/`: one module per rule, each with its own tests.

Every rule implements the `Rule` trait (`id`, `description`, `check`).
Rules that can repair violations also implement `Fixable` and return
themselves from `Rule::as_fixable`.

### Adding a rule

1. Create a module in `src/rules/` implementing `Rule` (and `Fixable` if
   relevant), with its tests built on `Document::from_content()`.
2. If fixable, implement `as_fixable` in its `Rule` impl to return
   `Some(self)`, and choose when the fix runs with `Fixable::stage`.
3. For a matter of taste, return `false` from `Rule::is_enabled_by_default`: an
   update must not break the CI of a project over a style it did not choose.
4. If its violations depend on other files, return `true` from
   `Rule::depends_on_other_files`: ORG014 then keeps the `# noqa` comments that
   seem useless when a file is linted alone.
5. Register it in `text_rules()` in `src/rules/mod.rs`, which `all_rules()`
   completes with ORG014.

## License

MIT. See [LICENSE](LICENSE).

## Author

Cyprien Le Pannérer
