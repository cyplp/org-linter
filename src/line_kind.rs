//! Classification of the lines of an Org document.
//!
//! Rules need to know what a line is (a heading, a table row, code inside a
//! block...) before deciding whether it violates anything. Doing it in one
//! place keeps every rule consistent with Org's syntax.

use std::ops::Range;

/// What a line is in the structure of an Org document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    Blank,
    Heading {
        level: usize,
    },
    /// `SCHEDULED:`, `DEADLINE:` or `CLOSED:` right after a heading.
    Planning,
    /// `:NAME:` opening a drawer that is closed by `:END:`.
    DrawerStart,
    /// `:PROPERTIES:` opening a drawer that is closed by `:END:`.
    PropertyDrawerStart,
    /// `:END:` closing a drawer.
    DrawerEnd,
    /// `:KEY: value` line of a property drawer: raw data, which Org returns
    /// as written (`org-entry-get`) and never parses as Org text.
    Property,
    /// `#+BEGIN_X` or `#+END_X` line of a verbatim block.
    BlockBoundary,
    /// Line inside a verbatim block: code or text Org does not parse.
    InsideBlock,
    TableRow,
    /// `#` alone or followed by a space.
    Comment,
    /// `# noqa:` or `# noqa-next-line:` comment of the linter itself.
    NoqaDirective,
    /// `#+KEYWORD` line (or `#!`) outside verbatim blocks.
    Directive,
    Text,
}

impl LineKind {
    pub fn heading_level(self) -> Option<usize> {
        match self {
            LineKind::Heading { level } => Some(level),
            _ => None,
        }
    }

    pub fn opens_drawer(self) -> bool {
        matches!(self, LineKind::DrawerStart | LineKind::PropertyDrawerStart)
    }

    /// Org comment lines, the linter's own directives included.
    pub fn is_comment(self) -> bool {
        matches!(self, LineKind::Comment | LineKind::NoqaDirective)
    }

    /// Lines of verbatim blocks: rules must neither interpret nor rewrite
    /// them. The `#+BEGIN_`/`#+END_` lines are included, their header
    /// arguments are not Org text either.
    pub fn is_verbatim(self) -> bool {
        matches!(self, LineKind::BlockBoundary | LineKind::InsideBlock)
    }
}

/// Blocks whose content is not Org markup (source code, export snippets) or
/// has significant whitespace (verse).
const VERBATIM_BLOCKS: [&str; 5] = ["SRC", "EXAMPLE", "EXPORT", "COMMENT", "VERSE"];

const BLOCK_BEGIN_PREFIX: &str = "#+BEGIN_";

const PLANNING_KEYWORDS: [&str; 3] = ["SCHEDULED:", "DEADLINE:", "CLOSED:"];

const NOQA_DIRECTIVE_PREFIXES: [&str; 2] = ["# noqa:", "# noqa-next-line:"];

/// Classify every line of a document.
///
/// ```
/// use org_linter::line_kind::{classify_lines, LineKind};
///
/// let lines = ["* Heading", "#+BEGIN_SRC org", "* Code", "#+END_SRC"].map(String::from);
///
/// assert_eq!(
///     classify_lines(&lines),
///     [
///         LineKind::Heading { level: 1 },
///         LineKind::BlockBoundary,
///         LineKind::InsideBlock,
///         LineKind::BlockBoundary,
///     ]
/// );
/// ```
pub fn classify_lines(lines: &[String]) -> Vec<LineKind> {
    let mut kinds: Vec<Option<LineKind>> = vec![None; lines.len()];
    mark_verbatim_blocks(lines, &mut kinds);

    for line_idx in 0..lines.len() {
        if kinds[line_idx].is_some() {
            continue;
        }

        let line = &lines[line_idx];
        let previous_kind = line_idx
            .checked_sub(1)
            .and_then(|previous_idx| kinds[previous_idx]);
        let drawer_end = is_drawer_start(line)
            .then(|| find_drawer_end(lines, &kinds, line_idx + 1))
            .flatten();

        let kind = if let Some(level) = heading_level(line) {
            LineKind::Heading { level }
        } else if line.trim().is_empty() {
            LineKind::Blank
        } else if let Some(end_idx) = drawer_end {
            kinds[end_idx] = Some(LineKind::DrawerEnd);
            if is_property_drawer_start(line) {
                mark_node_properties(lines, &mut kinds, line_idx + 1..end_idx);
                LineKind::PropertyDrawerStart
            } else {
                LineKind::DrawerStart
            }
        } else if is_planning_line(line) && matches!(previous_kind, Some(LineKind::Heading { .. }))
        {
            LineKind::Planning
        } else {
            classify_simple_line(line)
        };
        kinds[line_idx] = Some(kind);
    }

    kinds
        .into_iter()
        .map(|kind| kind.unwrap_or(LineKind::Text))
        .collect()
}

/// Kinds that depend on the line alone, once structure has been handled.
fn classify_simple_line(line: &str) -> LineKind {
    let trimmed = line.trim_start();
    if NOQA_DIRECTIVE_PREFIXES
        .iter()
        .any(|prefix| trimmed.starts_with(prefix))
    {
        LineKind::NoqaDirective
    } else if trimmed == "#" || trimmed.starts_with("# ") {
        LineKind::Comment
    } else if trimmed.starts_with("#+") || trimmed.starts_with("#!") {
        LineKind::Directive
    } else if trimmed.starts_with('|') {
        LineKind::TableRow
    } else {
        LineKind::Text
    }
}

/// Lines of the drawer holding the properties of the file, where org-roam
/// keeps the ID of a note.
///
/// As `org-element` reads the start of a file: a `:PROPERTIES:` drawer of
/// properties only, first element of the file, or second right after a
/// comment. Blank lines may come before them, not between them. Org reads
/// any other drawer as a plain one.
///
/// ```
/// # use std::path::PathBuf;
/// # use org_linter::document::Document;
/// use org_linter::line_kind::file_property_drawer;
///
/// let content = "# A note\n:PROPERTIES:\n:ID: 42\n:END:\nText\n";
/// let document = Document::from_content(PathBuf::from("notes.org"), content.to_string());
///
/// assert_eq!(file_property_drawer(&document.line_kinds()), Some(1..4));
/// ```
pub fn file_property_drawer(kinds: &[LineKind]) -> Option<Range<usize>> {
    let first_element_idx = kinds.iter().position(|kind| *kind != LineKind::Blank)?;
    let comment_line_count = kinds[first_element_idx..]
        .iter()
        .take_while(|kind| kind.is_comment())
        .count();
    let drawer_idx = first_element_idx + comment_line_count;
    if kinds.get(drawer_idx) != Some(&LineKind::PropertyDrawerStart) {
        return None;
    }

    let drawer_lines = drawer_idx..drawer_idx + drawer_line_count(&kinds[drawer_idx..]);
    let holds_only_properties = kinds[drawer_lines.clone()]
        .iter()
        .skip(1)
        .all(|kind| matches!(kind, LineKind::Property | LineKind::DrawerEnd));
    holds_only_properties.then_some(drawer_lines)
}

/// Index of the first line of the element each line belongs to.
///
/// An element is what a comment line cannot be put inside of: a table (it
/// would be split), a verbatim block (the code would change), a drawer (a
/// property drawer holds nothing but properties), or a heading with its
/// metadata (see `first_line_after_metadata`). Every other line is its own
/// element.
///
/// ```
/// # use std::path::PathBuf;
/// # use org_linter::document::Document;
/// use org_linter::line_kind::element_starts;
///
/// let content = "Text\n| a |\n| b |\nText\n";
/// let document = Document::from_content(PathBuf::from("notes.org"), content.to_string());
///
/// // The table is a single element, which starts at index 1.
/// assert_eq!(element_starts(&document.line_kinds()), [0, 1, 1, 3]);
/// ```
pub fn element_starts(kinds: &[LineKind]) -> Vec<usize> {
    let mut starts = Vec::with_capacity(kinds.len());
    let mut line_idx = 0;

    while line_idx < kinds.len() {
        let line_count = element_line_count(&kinds[line_idx..]);
        starts.extend(std::iter::repeat_n(line_idx, line_count));
        line_idx += line_count;
    }

    starts
}

/// Number of lines of the element starting at `kinds[0]`.
fn element_line_count(kinds: &[LineKind]) -> usize {
    match kinds[0] {
        LineKind::TableRow => kinds
            .iter()
            .take_while(|kind| **kind == LineKind::TableRow)
            .count(),
        // Scanning forward, the first boundary met is a begin line.
        LineKind::BlockBoundary => {
            let inside_count = kinds[1..]
                .iter()
                .take_while(|kind| **kind == LineKind::InsideBlock)
                .count();
            let has_closing_line = kinds.get(1 + inside_count) == Some(&LineKind::BlockBoundary);
            1 + inside_count + usize::from(has_closing_line)
        }
        LineKind::Heading { .. } => first_line_after_metadata(kinds, 0),
        LineKind::DrawerStart | LineKind::PropertyDrawerStart => drawer_line_count(kinds),
        _ => 1,
    }
}

/// Number of lines of the drawer starting at `kinds[0]`, `:END:` included.
fn drawer_line_count(kinds: &[LineKind]) -> usize {
    // Drawers do not nest: the start is closed by the next `:END:`, which
    // the classification guarantees to exist.
    kinds
        .iter()
        .position(|kind| *kind == LineKind::DrawerEnd)
        .map_or(kinds.len(), |end_idx| end_idx + 1)
}

/// Index of the first line after the metadata of the heading at
/// `heading_idx`: its planning line and the drawers right after it.
///
/// Org requires the planning line to follow the heading, and the property
/// drawer to follow them; the drawers it adds there (`:LOGBOOK:`) go with
/// them. Nothing may be inserted in between, and the blank line that
/// separates the heading from its text comes after them.
///
/// ```
/// # use std::path::PathBuf;
/// # use org_linter::document::Document;
/// use org_linter::line_kind::first_line_after_metadata;
///
/// let content = "* Task\nSCHEDULED: <2026-03-02 Mon>\n:LOGBOOK:\n:END:\nText\n";
/// let document = Document::from_content(PathBuf::from("notes.org"), content.to_string());
///
/// assert_eq!(first_line_after_metadata(&document.line_kinds(), 0), 4);
/// ```
pub fn first_line_after_metadata(kinds: &[LineKind], heading_idx: usize) -> usize {
    let mut line_idx = heading_idx + 1;

    if kinds.get(line_idx) == Some(&LineKind::Planning) {
        line_idx += 1;
    }

    while kinds.get(line_idx).is_some_and(|kind| kind.opens_drawer()) {
        line_idx += drawer_line_count(&kinds[line_idx..]);
    }

    line_idx
}

fn mark_verbatim_blocks(lines: &[String], kinds: &mut [Option<LineKind>]) {
    let mut line_idx = 0;
    while line_idx < lines.len() {
        let block_end = verbatim_block_name(&lines[line_idx])
            .and_then(|name| find_block_end(lines, line_idx + 1, &name));

        match block_end {
            Some(end_idx) => {
                kinds[line_idx] = Some(LineKind::BlockBoundary);
                kinds[line_idx + 1..end_idx].fill(Some(LineKind::InsideBlock));
                kinds[end_idx] = Some(LineKind::BlockBoundary);
                line_idx = end_idx + 1;
            }
            None => line_idx += 1,
        }
    }
}

fn verbatim_block_name(line: &str) -> Option<String> {
    let upper = line.trim().to_ascii_uppercase();
    let name = upper
        .strip_prefix(BLOCK_BEGIN_PREFIX)?
        .split_whitespace()
        .next()?
        .to_string();
    VERBATIM_BLOCKS.contains(&name.as_str()).then_some(name)
}

/// Org only treats `#+BEGIN_X` as a block when a matching `#+END_X` exists:
/// an unterminated one is plain text.
fn find_block_end(lines: &[String], from_idx: usize, name: &str) -> Option<usize> {
    let end_marker = format!("#+END_{name}");
    lines
        .iter()
        .skip(from_idx)
        .position(|line| line.trim().to_ascii_uppercase() == end_marker)
        .map(|offset| from_idx + offset)
}

fn heading_level(line: &str) -> Option<usize> {
    let level = line.chars().take_while(|&ch| ch == '*').count();
    if level == 0 {
        return None;
    }
    let rest = &line[level..];
    (rest.is_empty() || rest.starts_with(' ')).then_some(level)
}

fn is_planning_line(line: &str) -> bool {
    let trimmed = line.trim_start();
    PLANNING_KEYWORDS
        .iter()
        .any(|keyword| trimmed.starts_with(keyword))
}

fn is_drawer_start(line: &str) -> bool {
    let trimmed = line.trim();
    let Some(name) = trimmed
        .strip_prefix(':')
        .and_then(|rest| rest.strip_suffix(':'))
    else {
        return false;
    };
    !name.is_empty()
        && !name.eq_ignore_ascii_case("END")
        && name
            .chars()
            .all(|ch| ch.is_alphanumeric() || ch == '_' || ch == '-')
}

fn is_drawer_end(line: &str) -> bool {
    line.trim().eq_ignore_ascii_case(":END:")
}

fn is_property_drawer_start(line: &str) -> bool {
    line.trim().eq_ignore_ascii_case(":PROPERTIES:")
}

/// `:KEY: value` or `:KEY:` line, as `org-property-re` reads it: a key of
/// non-blank characters, colons included, closed by a colon followed by a
/// blank or the end of the line.
fn is_node_property(line: &str) -> bool {
    let Some(rest) = line.trim_start().strip_prefix(':') else {
        return false;
    };

    let key_and_colon = rest.split(char::is_whitespace).next().unwrap_or_default();
    key_and_colon.len() > 1 && key_and_colon.ends_with(':')
}

/// Byte offset of the value of the property that `line`, of kind `kind`,
/// sets: `:KEY: value` in a drawer, or `#+PROPERTY: KEY value` for the whole
/// file. Length of the line when the value is empty, `None` when the line
/// sets no property.
///
/// ```
/// use org_linter::line_kind::{property_value_start, LineKind};
///
/// let starts = [
///     property_value_start(":ID: 42", LineKind::Property),
///     property_value_start("Text", LineKind::Text),
/// ];
/// assert_eq!(starts, [Some(5), None]);
/// ```
pub fn property_value_start(line: &str, kind: LineKind) -> Option<usize> {
    let key_and_value = match kind {
        LineKind::Property => line,
        LineKind::Directive => strip_property_keyword(line)?,
        _ => return None,
    };

    let key_start = key_and_value.trim_start();
    let after_key = key_start
        .find(char::is_whitespace)
        .map_or("", |key_len| &key_start[key_len..]);
    Some(line.len() - after_key.trim_start().len())
}

fn strip_property_keyword(line: &str) -> Option<&str> {
    let (keyword, value) = line.split_once(':')?;
    keyword
        .trim_start()
        .eq_ignore_ascii_case("#+PROPERTY")
        .then_some(value)
}

/// Mark the `:KEY: value` lines of a property drawer. A line of another
/// form keeps its kind: Org then no longer reads the drawer as properties,
/// but its `:KEY: value` lines are still meant as data.
fn mark_node_properties(
    lines: &[String],
    kinds: &mut [Option<LineKind>],
    line_range: Range<usize>,
) {
    for line_idx in line_range {
        if is_node_property(&lines[line_idx]) {
            kinds[line_idx] = Some(LineKind::Property);
        }
    }
}

/// A drawer without `:END:` is not a drawer for Org. A heading ends the
/// section, so a drawer cannot be closed past it, nor inside a block.
fn find_drawer_end(lines: &[String], kinds: &[Option<LineKind>], from_idx: usize) -> Option<usize> {
    for line_idx in from_idx..lines.len() {
        if kinds[line_idx].is_some() || heading_level(&lines[line_idx]).is_some() {
            return None;
        }
        if is_drawer_end(&lines[line_idx]) {
            return Some(line_idx);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use LineKind::*;

    fn kinds(src: &str) -> Vec<LineKind> {
        let lines: Vec<String> = src.lines().map(String::from).collect();
        classify_lines(&lines)
    }

    #[test]
    fn classifies_heading_section() {
        let src = "* TODO x\nSCHEDULED: <2026-12-20 Sun>\n:PROPERTIES:\n:ID: 1\n:END:\n\ntext\n";
        let expected = vec![
            Heading { level: 1 },
            Planning,
            PropertyDrawerStart,
            Property,
            DrawerEnd,
            Blank,
            Text,
        ];
        assert_eq!(kinds(src), expected);
    }

    #[test]
    fn only_property_drawers_hold_properties() {
        let src =
            ":properties:\n:ID:       abc\n:ROAM_ALIASES:\n:header-args:python: :results output\n\
                   not a property\n:END:\n:LOGBOOK:\n:foo: bar\n:END:\n";
        let expected = vec![
            PropertyDrawerStart,
            Property,
            Property,
            Property,
            Text,
            DrawerEnd,
            DrawerStart,
            Text,
            DrawerEnd,
        ];
        assert_eq!(kinds(src), expected);
    }

    #[test]
    fn file_property_drawer_is_read_as_org_does() {
        // Expected values given by Emacs: the `property-drawer` element of
        // `org-element-parse-buffer` before the first heading.
        let cases = [
            (":PROPERTIES:\n:ID: abc\n:END:\n#+title: Z\n", Some(0..3)),
            ("\n\n:PROPERTIES:\n:ID: abc\n:END:\n", Some(2..5)),
            ("# a\n# b\n:PROPERTIES:\n:ID: abc\n:END:\n", Some(2..5)),
            ("\n# comment\n:PROPERTIES:\n:ID: abc\n:END:\n", Some(2..5)),
            (
                "# noqa: ORG010\n:properties:\n:ID: abc\n:end:\n",
                Some(1..4),
            ),
            ("  :PROPERTIES:\n  :ID: abc\n  :END:\n* H\n", Some(0..3)),
            (":PROPERTIES:\n:END:\n", Some(0..2)),
            ("# comment\n\n:PROPERTIES:\n:ID: abc\n:END:\n", None),
            ("# a\n\n# b\n:PROPERTIES:\n:ID: abc\n:END:\n", None),
            ("#+title: Z\n:PROPERTIES:\n:ID: abc\n:END:\n", None),
            ("text\n:PROPERTIES:\n:ID: abc\n:END:\n", None),
            (":PROPERTIES:\ntext\n:END:\n", None),
            (":PROPERTIES:\n:ID: abc\n\n:END:\n", None),
            (":LOGBOOK:\n- note\n:END:\n", None),
            (
                "#+BEGIN_COMMENT\nx\n#+END_COMMENT\n:PROPERTIES:\n:ID: abc\n:END:\n",
                None,
            ),
            ("* H\n:PROPERTIES:\n:ID: abc\n:END:\n", None),
        ];

        let drawers: Vec<Option<Range<usize>>> = cases
            .iter()
            .map(|(src, _)| file_property_drawer(&kinds(src)))
            .collect();

        let expected: Vec<Option<Range<usize>>> =
            cases.iter().map(|(_, drawer)| drawer.clone()).collect();
        assert_eq!(drawers, expected);
    }

    #[test]
    fn classifies_comments_directives_and_tables() {
        let src = "#+TITLE: x\n# comment\n#\n#tag\n| a | b |\n#!shebang\n";
        let expected = vec![Directive, Comment, Comment, Text, TableRow, Directive];
        assert_eq!(kinds(src), expected);
    }

    #[test]
    fn verbatim_block_covers_markers_and_content() {
        let src = "text\n#+begin_src org\n* code\n\n#+end_src\nafter\n";
        let expected = vec![
            Text,
            BlockBoundary,
            InsideBlock,
            InsideBlock,
            BlockBoundary,
            Text,
        ];
        assert_eq!(kinds(src), expected);
    }

    #[test]
    fn unterminated_block_is_directive() {
        assert_eq!(kinds("#+BEGIN_EXAMPLE\ntext\n"), vec![Directive, Text]);
    }

    #[test]
    fn org_markup_block_is_not_verbatim() {
        assert_eq!(
            kinds("#+BEGIN_QUOTE\ntext\n#+END_QUOTE\n"),
            vec![Directive, Text, Directive]
        );
    }

    #[test]
    fn block_needs_matching_end() {
        let expected = vec![BlockBoundary, InsideBlock, BlockBoundary];
        assert_eq!(kinds("#+BEGIN_SRC\n#+END_EXAMPLE\n#+END_SRC\n"), expected);
    }

    #[test]
    fn unterminated_drawer_is_text() {
        assert_eq!(
            kinds("* x\n:PROPERTIES:\n:ID: 1\n"),
            vec![Heading { level: 1 }, Text, Text]
        );
    }

    #[test]
    fn drawer_cannot_close_past_a_heading() {
        let expected = vec![Text, Heading { level: 1 }, Text];
        assert_eq!(kinds(":LOGBOOK:\n* H\n:END:\n"), expected);
    }

    #[test]
    fn planning_needs_a_heading_just_before() {
        assert_eq!(
            kinds("text\nSCHEDULED: <2026-12-20 Sun>\n"),
            vec![Text, Text]
        );
    }

    #[test]
    fn star_without_space_is_not_heading() {
        assert_eq!(kinds("*bold* text\n**\n"), vec![Text, Heading { level: 2 }]);
    }

    #[test]
    fn noqa_directives_have_their_own_kind() {
        let src = "# noqa: ORG005\n# noqa-next-line: ORG002\n# note\n";
        assert_eq!(kinds(src), vec![NoqaDirective, NoqaDirective, Comment]);
    }

    #[test]
    fn element_starts_group_headings_with_metadata_and_drawers() {
        let src = "* H\nSCHEDULED: x\n:PROPERTIES:\n:ID: 1\n:END:\n:LOGBOOK:\n- note\n:END:\n\
                   text\n:NOTES:\nx\n:END:\n* B\n";
        let expected = vec![0, 0, 0, 0, 0, 0, 0, 0, 8, 9, 9, 9, 12];
        assert_eq!(element_starts(&kinds(src)), expected);
    }

    #[test]
    fn element_starts_group_tables_and_blocks() {
        let src =
            "text\n| a |\n| b |\n#+BEGIN_SRC\ncode\n#+END_SRC\n#+BEGIN_SRC\n#+END_SRC\nafter\n";
        assert_eq!(element_starts(&kinds(src)), vec![0, 1, 1, 3, 3, 3, 6, 6, 8]);
    }
}
