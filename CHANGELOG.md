# Changelog

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/). Before
1.0.0, a minor version may break compatibility.

## [0.3.0] - 2026-12-23

### Added

- ORG015 reports the blocks and drawers that are not closed, or that a heading
  cuts, and the end lines that close nothing.
- ORG016 reports the `SCHEDULED:`, `DEADLINE:` and `CLOSED:` lines that Org ignores
  because they do not follow a heading.
- ORG017 reports the `:PROPERTIES:` drawers that Org ignores, because of their place
  or of a line that is not a property.
- ORG018 reports the timestamps whose date or time does not exist, or whose day name
  is wrong. `--fix` corrects the day name.
- ORG019 reports Markdown links, bold and code blocks. `--fix` converts links and
  code blocks to Org.
- ORG020 reports the `:ID:` set several times, even in different files, and the
  `:CUSTOM_ID:` set several times in a file.
- ORG021 reports the `[[#custom-id]]` and `[[*Title]]` links that lead nowhere.
- ORG022 reports the links to files that do not exist.
- ORG023 reports the footnotes without definition or reference, or defined twice.
- ORG024 reports the statistics cookies, `[1/3]` or `[33%]`, that are out of date.
  `--fix` updates them.
- ORG025 reports the source blocks without language.
- ORG026 reports the headings without title, such as `* TODO :home:`.
- ORG027 reports the headings that have the same title and the same parent.
- A rule may be disabled by default: `enable` in the configuration, or `--select`,
  runs it, and `--list-rules` tells which ones are.
- ORG028 reports the keywords that are not in lowercase, or uppercase with
  `keyword_case`. `--fix` converts them. Disabled by default.
- ORG029 reports the items whose bullet is not that of the first one of their list.
  `--fix` gives it to them. Disabled by default.
- ORG030 reports the headings that end with `.`, `,`, `;` or `:`. Disabled by
  default.
- ORG031 reports the `[[id:...]]` links that lead to no note, when a directory is
  linted. Disabled by default.
- `--diff` shows what `--fix` would change as a patch, without changing any file, and
  exits with status `1` if there is something to fix.

### Changed

- Library: `all_rules` takes `RulePorts` instead of a title resolver.
- Library: `LintOptions`, `Config` and `RuleSettings` have new fields, for `enable`,
  the settings of the new rules, and the IDs of the other files.

### Fixed

- ORG013 no longer breaks Markdown links: `--fix` turned `[text](https://a.org)`
  into `[text]([[https://a.org][a.org]])`.
- `--fix` keeps the space after the stars of a heading without title. ORG002 and
  ORG014 removed it, which makes the heading plain text for Org: its content and
  properties joined the section above. If you ran `--fix` with an earlier version,
  look for these lines with `grep -rnE --include='*.org' '^\*+[[:cntrl:]]?$' .`.
- `--fix` no longer makes a heading of `*<TAB>text`, which Org reads as text.
  ORG003 still reports the tab.
- `--fix` keeps the no-break spaces at the end of a line, as `--check` does not
  report them.
- A line of stars alone, such as `***`, is no longer read as a heading.
- The lines of LaTeX environments are left as written: `--fix` could make a table,
  a link or a list of them.
- `--add-noqa` no longer puts a comment between a table or a block and its keywords,
  such as `#+NAME:`, its `#+TBLFM:` or its `#+RESULTS:`, which Org then lost. A
  `# noqa-next-line` above them covers them all.
- Library: `element_starts` takes the lines too.

## [0.2.0] - 2026-12-22

If you ran `--fix` with 0.1.0, look for links that start with `[[https:` or
`[[http:` without the two slashes, and put them back: ORG013 removed them.

### Changed

These changes may break scripts, or a CI job that used to pass:

- Violations go to stdout instead of stderr, sorted by line, in the GNU error
  format: `notes.org:3: [ORG002] Trailing whitespace`. Those of the whole file
  point to line 1.
- The exit status is `2` for errors: unknown rule ID, path that does not exist,
  file that cannot be read or written. 0.1.0 returned `0` or `1`.
- `--fix` reports the violations that remain, and exits with status `1` if there
  are any.
- A file named on the command line is linted whatever its extension.
- `--fix` no longer uses the network. It describes the links made from bare URLs
  (ORG013) by their domain, unless `--fetch-titles` is given.
- `--add-noqa` writes `# noqa-next-line:` comments above the text instead of
  `# noqa:` at the end of lines, which Org exports as text. It skips violations
  that are already silenced. The `# noqa:` comments of 0.1.0 still work.
- ORG003 replaces a tab by spaces up to the next tab stop, every 8 columns,
  instead of 4 spaces.
- ORG005 measures links by their description, and accepts a line whose excess
  has no space, such as a long URL.
- ORG011 only reports headings without any parent. Skipped levels are left to
  ORG001.
- ORG012 aligns tables like Emacs: numbers to the right, wide characters on two
  columns, links by their description.
- Rust 1.88 or later is required.
- Library: most of the public API changed.

### Added

- ORG014 reports the `# noqa` comments that name an unknown rule, or that silence
  nothing. `--fix` removes the latter.
- Configuration file `.org-linter.toml`, and `--config` to use another one: ignored
  rules, excluded paths and rule settings.
- `--ignore` to skip rules.
- `# noqa-next-line:` comments, which cover a whole table, block or drawer.

### Fixed

- `--fix` leaves the content of source, example and other verbatim blocks
  untouched: it used to replace the tabs of Makefiles, for instance. ORG005 is the
  only rule that still checks the lines of blocks.
- `--fix` keeps Windows line endings and the byte order mark.
- `--fix` writes files atomically: an interrupted run does not truncate them.
- `--fix` applied to a file silenced by `# noqa` no longer mixes up its lines.
- One run of `--fix` is enough, even when a fix makes another one necessary.
- ORG003 leaves the values of properties as written.
- ORG006 accepts planning lines and drawers right after a heading.
- ORG008 accepts comments and the property drawer of org-roam notes at the start
  of the file.
- ORG012 keeps the indentation of tables, and accepts cells that start with a
  dash.
- ORG013 keeps the `//` of the URLs it links, and leaves out the punctuation that
  follows them.
- ORG013 ignores URLs in inline code, angle links, keywords and property values.
- ORG013 fetches page titles up to 16 at a time, and each page once per run. It
  reads HTML pages only, and no more than 2 MiB of each.
- ORG013 decodes every HTML entity of page titles, and removes the brackets that
  would break the link.
- Directories that cannot be read are reported instead of being skipped, and
  Emacs lock files (`.#notes.org`) are ignored.
- A file reached several ways is linted once.
- No more crash when the output is closed early, as with `org-linter . | head`.

## [0.1.0] - 2026-12-20

First release.

[0.3.0]: https://crates.io/crates/org-linter/0.3.0
[0.2.0]: https://crates.io/crates/org-linter/0.2.0
[0.1.0]: https://crates.io/crates/org-linter/0.1.0
