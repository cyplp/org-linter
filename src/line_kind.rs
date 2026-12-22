//! Classification of the lines of an Org document.
//!
//! Rules need to know what a line is (a heading, a table row, code inside a
//! block...) before deciding whether it violates anything. Doing it in one
//! place keeps every rule consistent with Org's syntax.

use std::collections::HashMap;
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
    /// Line of a LaTeX environment, from `\begin{x}` to `\end{x}`, both
    /// included: Org copies it as written.
    LatexEnvironment,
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

    /// Lines where Org reads markup, such as links. Keywords, planning and
    /// properties hold data.
    pub fn is_org_text(self) -> bool {
        matches!(
            self,
            LineKind::Text | LineKind::TableRow | LineKind::Heading { .. }
        )
    }

    /// Lines of verbatim blocks and of LaTeX environments: rules must neither
    /// interpret nor rewrite them. The `#+BEGIN_`/`#+END_` lines are included,
    /// their header arguments are not Org text either.
    pub fn is_verbatim(self) -> bool {
        matches!(
            self,
            LineKind::BlockBoundary | LineKind::InsideBlock | LineKind::LatexEnvironment
        )
    }
}

/// Blocks whose content is not Org markup (source code, export snippets) or
/// has significant whitespace (verse).
pub(crate) const VERBATIM_BLOCKS: [&str; 5] = ["SRC", "EXAMPLE", "EXPORT", "COMMENT", "VERSE"];

const BLOCK_BEGIN_PREFIX: &str = "#+BEGIN_";

/// Keywords that Org reads as part of the element below them, besides the
/// `#+ATTR_X:` ones (`org-element-affiliated-keywords`).
const AFFILIATED_KEYWORDS: [&str; 13] = [
    "CAPTION", "DATA", "HEADER", "HEADERS", "LABEL", "NAME", "PLOT", "RESNAME", "RESULT",
    "RESULTS", "SOURCE", "SRCNAME", "TBLNAME",
];

const ATTRIBUTE_PREFIX: &str = "#+ATTR_";

const LATEX_BEGIN_PREFIX: &str = "\\begin{";
const LATEX_END_PREFIX: &str = "\\end{";

pub(crate) const PLANNING_KEYWORDS: [&str; 3] = ["SCHEDULED:", "DEADLINE:", "CLOSED:"];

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
    let mut drawer_search_end = 0;

    for line_idx in 0..lines.len() {
        if kinds[line_idx].is_some() {
            continue;
        }

        let line = &lines[line_idx];
        let previous_kind = line_idx
            .checked_sub(1)
            .and_then(|previous_idx| kinds[previous_idx]);
        let drawer_end = if is_drawer_start(line) {
            // Every search started before the line where one ended would end
            // there too. Without this, a file of unclosed drawers would be
            // read again from each of its lines.
            if drawer_search_end <= line_idx {
                drawer_search_end = find_drawer_search_end(lines, &kinds, line_idx + 1);
            }
            is_open_drawer_end(lines, &kinds, drawer_search_end).then_some(drawer_search_end)
        } else {
            None
        };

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
/// # use org_linter::document::Document;
/// use org_linter::line_kind::file_property_drawer;
///
/// let content = "# A note\n:PROPERTIES:\n:ID: 42\n:END:\nText\n";
/// let document = Document::from_content(content);
///
/// assert_eq!(file_property_drawer(&document.line_kinds()), Some(1..4));
/// ```
pub fn file_property_drawer(kinds: &[LineKind]) -> Option<Range<usize>> {
    let drawer_idx = file_property_drawer_place(kinds)?;
    if kinds.get(drawer_idx) != Some(&LineKind::PropertyDrawerStart) {
        return None;
    }

    first_foreign_line(kinds, drawer_idx)
        .is_none()
        .then(|| drawer_idx..drawer_idx + drawer_line_count(&kinds[drawer_idx..]))
}

/// Where the drawer holding the properties of the file must start. `None` in
/// a blank file.
fn file_property_drawer_place(kinds: &[LineKind]) -> Option<usize> {
    let first_element_idx = kinds.iter().position(|kind| *kind != LineKind::Blank)?;
    let comment_line_count = kinds[first_element_idx..]
        .iter()
        .take_while(|kind| kind.is_comment())
        .count();
    Some(first_element_idx + comment_line_count)
}

/// Whether Org looks for a property drawer on this line: right after a heading
/// or its planning, not even another drawer in between, or at the start of the
/// file.
pub(crate) fn is_property_drawer_place(kinds: &[LineKind], line_idx: usize) -> bool {
    // The classification only knows planning right after a heading.
    let is_after_heading = line_idx.checked_sub(1).is_some_and(|previous_idx| {
        matches!(
            kinds[previous_idx],
            LineKind::Heading { .. } | LineKind::Planning
        )
    });
    is_after_heading || file_property_drawer_place(kinds) == Some(line_idx)
}

/// Lines of the drawers that Org reads properties from.
pub(crate) fn property_drawers(kinds: &[LineKind]) -> Vec<Range<usize>> {
    (0..kinds.len())
        .filter(|&line_idx| {
            kinds[line_idx] == LineKind::PropertyDrawerStart
                && is_property_drawer_place(kinds, line_idx)
                && first_foreign_line(kinds, line_idx).is_none()
        })
        .map(|line_idx| line_idx..line_idx + drawer_line_count(&kinds[line_idx..]))
        .collect()
}

/// First line of the property drawer starting at `drawer_idx` that is not a
/// property. Org then reads the whole drawer as a plain one.
pub(crate) fn first_foreign_line(kinds: &[LineKind], drawer_idx: usize) -> Option<usize> {
    let line_count = drawer_line_count(&kinds[drawer_idx..]);
    (drawer_idx + 1..drawer_idx + line_count)
        .find(|&line_idx| !matches!(kinds[line_idx], LineKind::Property | LineKind::DrawerEnd))
}

/// Index of the first line of the element each line belongs to.
///
/// An element is what a comment line cannot be put inside of: a table (it
/// would be split, or cut from its `#+TBLFM:`), a verbatim block (the code
/// would change), a drawer (a property drawer holds nothing but properties), or
/// a heading with its metadata (see `first_line_after_metadata`). Every other
/// line is its own element.
///
/// The keywords right above an element, such as `#+NAME:`, are part of it. So
/// are the `#+RESULTS:` of a source block: Babel would no longer find them
/// below a comment, and would insert them again.
///
/// ```
/// # use org_linter::document::Document;
/// use org_linter::line_kind::element_starts;
///
/// let content = "Text\n| a |\n| b |\nText\n";
/// let document = Document::from_content(content);
///
/// // The table is a single element, which starts at index 1.
/// assert_eq!(element_starts(&document.lines, &document.line_kinds()), [0, 1, 1, 3]);
/// ```
pub fn element_starts(lines: &[String], kinds: &[LineKind]) -> Vec<usize> {
    let mut starts = Vec::with_capacity(kinds.len());
    let mut line_idx = 0;

    while line_idx < kinds.len() {
        let line_count = element_line_count(&lines[line_idx..], &kinds[line_idx..]);
        starts.extend(std::iter::repeat_n(line_idx, line_count));
        line_idx += line_count;
    }

    starts
}

/// Number of lines of the element starting at `lines[0]`, with its results if
/// it is a source block.
fn element_line_count(lines: &[String], kinds: &[LineKind]) -> usize {
    let mut line_count = captioned_line_count(lines, kinds);
    let mut body_idx = affiliated_keywords(lines, kinds).len();

    // The results may be a source block, with results of its own.
    while is_babel_source(lines, kinds, body_idx) {
        let blank_count = kinds[line_count..]
            .iter()
            .take_while(|kind| **kind == LineKind::Blank)
            .count();
        let results_idx = line_count + blank_count;
        let (lines, kinds) = (&lines[results_idx..], &kinds[results_idx..]);
        let keywords = affiliated_keywords(lines, kinds);
        if !keywords.iter().any(|line| has_keyword(line, "RESULTS")) {
            break;
        }

        line_count = results_idx + captioned_line_count(lines, kinds);
        body_idx = results_idx + keywords.len();
    }

    line_count
}

/// Number of lines of the element starting at `lines[0]`, with the keywords
/// above it.
fn captioned_line_count(lines: &[String], kinds: &[LineKind]) -> usize {
    let keyword_count = affiliated_keywords(lines, kinds).len();
    let can_have_keywords = kinds.get(keyword_count).is_some_and(|kind| match kind {
        LineKind::Directive => {
            is_dynamic_or_parsed_block(&lines[keyword_count])
                || has_keyword(&lines[keyword_count], "CALL")
        }
        LineKind::Blank | LineKind::Heading { .. } => false,
        kind => !kind.is_comment(),
    });

    if can_have_keywords || keyword_count == 0 {
        keyword_count + bare_line_count(&lines[keyword_count..], &kinds[keyword_count..])
    } else {
        keyword_count
    }
}

/// The lines, from the first one, of the keywords that Org reads as part of
/// the element below them.
fn affiliated_keywords<'line>(lines: &'line [String], kinds: &[LineKind]) -> &'line [String] {
    let count = lines
        .iter()
        .zip(kinds)
        .take_while(|(line, kind)| **kind == LineKind::Directive && is_affiliated_keyword(line))
        .count();
    &lines[..count]
}

fn is_affiliated_keyword(line: &str) -> bool {
    AFFILIATED_KEYWORDS
        .iter()
        .any(|keyword| has_keyword(line, keyword))
        || line
            .trim_start()
            .get(..ATTRIBUTE_PREFIX.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(ATTRIBUTE_PREFIX))
}

/// Whether the line is `#+KEYWORD:` or `#+KEYWORD[option]:`, whatever its case.
fn has_keyword(line: &str, keyword: &str) -> bool {
    line.trim_start()
        .strip_prefix("#+")
        .and_then(|rest| rest.split([':', '[']).next())
        .is_some_and(|name| name.eq_ignore_ascii_case(keyword))
}

/// `#+BEGIN_QUOTE` or `#+BEGIN: name`, whose lines are not verbatim.
fn is_dynamic_or_parsed_block(line: &str) -> bool {
    line.trim_start()
        .get(.."#+BEGIN".len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("#+BEGIN"))
}

/// Whether Babel runs what is on this line, and writes its results below.
fn is_babel_source(lines: &[String], kinds: &[LineKind], line_idx: usize) -> bool {
    match kinds.get(line_idx) {
        Some(LineKind::BlockBoundary) => {
            verbatim_block_name(&lines[line_idx]).is_some_and(|name| name == "SRC")
        }
        Some(LineKind::Directive) => has_keyword(&lines[line_idx], "CALL"),
        _ => false,
    }
}

/// Number of lines of the element starting at `lines[0]`, without keywords
/// above it.
fn bare_line_count(lines: &[String], kinds: &[LineKind]) -> usize {
    match kinds[0] {
        LineKind::TableRow => {
            let row_count = kinds
                .iter()
                .take_while(|kind| **kind == LineKind::TableRow)
                .count();
            let formula_count = lines[row_count..]
                .iter()
                .take_while(|line| has_keyword(line, "TBLFM"))
                .count();
            row_count + formula_count
        }
        // Scanning forward, the first boundary met is a begin line.
        LineKind::BlockBoundary => {
            let inside_count = kinds[1..]
                .iter()
                .take_while(|kind| **kind == LineKind::InsideBlock)
                .count();
            let has_closing_line = kinds.get(1 + inside_count) == Some(&LineKind::BlockBoundary);
            1 + inside_count + usize::from(has_closing_line)
        }
        LineKind::LatexEnvironment => kinds
            .iter()
            .take_while(|kind| **kind == LineKind::LatexEnvironment)
            .count(),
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
/// # use org_linter::document::Document;
/// use org_linter::line_kind::first_line_after_metadata;
///
/// let content = "* Task\nSCHEDULED: <2026-03-02 Mon>\n:LOGBOOK:\n:END:\nText\n";
/// let document = Document::from_content(content);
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
    // Once a name has no end line left, none of the following blocks of that
    // name has one: looking for it again from each would be quadratic.
    let mut unclosed_names: Vec<String> = vec![];
    let latex_bounds = LatexBounds::new(lines);
    let mut line_idx = 0;

    while line_idx < lines.len() {
        if let Some(end_idx) = latex_bounds.environment_end(lines, line_idx) {
            kinds[line_idx..=end_idx].fill(Some(LineKind::LatexEnvironment));
            line_idx = end_idx + 1;
            continue;
        }

        let name = verbatim_block_name(&lines[line_idx])
            .filter(|block_name| !unclosed_names.contains(block_name));
        let Some(name) = name else {
            line_idx += 1;
            continue;
        };

        match find_block_end(lines, line_idx + 1, &name) {
            Some(end_idx) => {
                kinds[line_idx] = Some(LineKind::BlockBoundary);
                kinds[line_idx + 1..end_idx].fill(Some(LineKind::InsideBlock));
                kinds[end_idx] = Some(LineKind::BlockBoundary);
                line_idx = end_idx + 1;
            }
            None => {
                unclosed_names.push(name);
                line_idx += 1;
            }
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

/// Lines that end LaTeX environments, by name, and headings, which no
/// environment goes past. Looked up instead of read again from each
/// `\begin{x}`: that would be quadratic when nothing is closed.
struct LatexBounds {
    end_lines: HashMap<String, Vec<usize>>,
    heading_lines: Vec<usize>,
}

impl LatexBounds {
    fn new(lines: &[String]) -> Self {
        let mut end_lines: HashMap<String, Vec<usize>> = HashMap::new();
        for (line_idx, line) in lines.iter().enumerate() {
            if let Some(name) = ended_latex_name(line) {
                end_lines.entry(name).or_default().push(line_idx);
            }
        }

        // Most documents have no environment.
        let heading_lines = if end_lines.is_empty() {
            vec![]
        } else {
            (0..lines.len())
                .filter(|&line_idx| heading_level(&lines[line_idx]).is_some())
                .collect()
        };
        Self {
            end_lines,
            heading_lines,
        }
    }

    /// Last line of the environment starting at `line_idx`, which may be the
    /// same line. Org reads one without end as text.
    fn environment_end(&self, lines: &[String], line_idx: usize) -> Option<usize> {
        if self.end_lines.is_empty() {
            return None;
        }

        let name = started_latex_name(&lines[line_idx])?;
        let end_idx = first_from(self.end_lines.get(&name)?, line_idx)?;
        first_from(&self.heading_lines, line_idx)
            .is_none_or(|heading_idx| end_idx < heading_idx)
            .then_some(end_idx)
    }
}

fn first_from(sorted_lines: &[usize], line_idx: usize) -> Option<usize> {
    let position = sorted_lines.partition_point(|&candidate| candidate < line_idx);
    sorted_lines.get(position).copied()
}

/// `align*` for a line starting with `\begin{align*}`, in lowercase: Org
/// ignores the case of the name.
fn started_latex_name(line: &str) -> Option<String> {
    let trimmed = line.trim_start_matches([' ', '\t']);
    let prefix = trimmed.get(..LATEX_BEGIN_PREFIX.len())?;
    if !prefix.eq_ignore_ascii_case(LATEX_BEGIN_PREFIX) {
        return None;
    }

    let (name, _) = trimmed[LATEX_BEGIN_PREFIX.len()..].split_once('}')?;
    latex_name(name)
}

/// `align*` for a line ending with `\end{align*}`, whatever is before.
fn ended_latex_name(line: &str) -> Option<String> {
    let before_brace = line.trim_end_matches([' ', '\t']).strip_suffix('}')?;
    let (before_name, name) = before_brace.rsplit_once('{')?;
    let prefix = LATEX_END_PREFIX.trim_end_matches('{');
    let prefix_start = before_name.len().checked_sub(prefix.len())?;
    before_name
        .get(prefix_start..)?
        .eq_ignore_ascii_case(prefix)
        .then(|| latex_name(name))?
}

fn latex_name(name: &str) -> Option<String> {
    let is_name = !name.is_empty()
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '*');
    is_name.then(|| name.to_ascii_lowercase())
}

/// Level of the heading that the line is, whatever is around it. The space
/// after the stars makes the heading: Org reads stars alone as text.
pub(crate) fn heading_level(line: &str) -> Option<usize> {
    let level = line.chars().take_while(|&ch| ch == '*').count();
    if level == 0 {
        return None;
    }
    line[level..].starts_with(' ').then_some(level)
}

/// The line without its trailing spaces and tabs, except the space without which a
/// heading that has no title would become text: its content would then belong
/// to the section above.
///
/// ```
/// use org_linter::line_kind::trim_line_end;
///
/// assert_eq!(["* Title  ", "**  "].map(trim_line_end), ["* Title", "** "]);
/// ```
pub fn trim_line_end(line: &str) -> &str {
    let trimmed = line.trim_end_matches([' ', '\t']);
    if heading_level(line).is_some() && heading_level(trimmed).is_none() {
        &line[..=trimmed.len()]
    } else {
        trimmed
    }
}

fn is_planning_line(line: &str) -> bool {
    let trimmed = line.trim_start();
    PLANNING_KEYWORDS
        .iter()
        .any(|keyword| trimmed.starts_with(keyword))
}

pub(crate) fn is_drawer_start(line: &str) -> bool {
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

pub(crate) fn is_drawer_end(line: &str) -> bool {
    line.trim().eq_ignore_ascii_case(":END:")
}

pub(crate) fn is_property_drawer_start(line: &str) -> bool {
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

/// Key of a `:KEY: value` line.
pub(crate) fn property_key(line: &str) -> Option<&str> {
    let key_and_colon = line.trim_start().strip_prefix(':')?;
    let key_and_colon = key_and_colon.split(char::is_whitespace).next()?;
    key_and_colon.strip_suffix(':')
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

/// Index of the line, from `from_idx`, that closes a drawer or that no drawer
/// can go past: a heading, which ends the section, or a line whose kind is
/// known, in a block or closing another drawer. A drawer may hold a LaTeX
/// environment. `lines.len()` if there is none.
fn find_drawer_search_end(lines: &[String], kinds: &[Option<LineKind>], from_idx: usize) -> usize {
    (from_idx..lines.len())
        .filter(|&line_idx| kinds[line_idx] != Some(LineKind::LatexEnvironment))
        .find(|&line_idx| {
            kinds[line_idx].is_some()
                || heading_level(&lines[line_idx]).is_some()
                || is_drawer_end(&lines[line_idx])
        })
        .unwrap_or(lines.len())
}

/// Whether the line closes a drawer that no other `:END:` closed. A drawer
/// without such a line is not a drawer for Org.
fn is_open_drawer_end(lines: &[String], kinds: &[Option<LineKind>], line_idx: usize) -> bool {
    line_idx < lines.len() && kinds[line_idx].is_none() && is_drawer_end(&lines[line_idx])
}

#[cfg(test)]
mod tests {
    use super::*;
    use LineKind::*;

    fn kinds(src: &str) -> Vec<LineKind> {
        let lines: Vec<String> = src.lines().map(String::from).collect();
        classify_lines(&lines)
    }

    fn starts(src: &str) -> Vec<usize> {
        let lines: Vec<String> = src.lines().map(String::from).collect();
        element_starts(&lines, &classify_lines(&lines))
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
        assert_eq!(
            kinds("*bold* text\n***\n** \n"),
            vec![Text, Text, Heading { level: 2 }]
        );
    }

    #[test]
    fn noqa_directives_have_their_own_kind() {
        let src = "# noqa: ORG005\n# noqa-next-line: ORG002\n# note\n";
        assert_eq!(kinds(src), vec![NoqaDirective, NoqaDirective, Comment]);
    }

    #[test]
    fn latex_environments_are_raw() {
        let src = concat!(
            "text\n  \\begin{align*}\n- a\n\n#+TITLE: b\n  x \\END{align*} \n- c\n",
            "\\begin{a} \\end{a}\n",
            ":NOTES:\n\\begin{a}\n\\end{a}\n:END:\n",
        );
        let expected = [
            vec![Text],
            vec![LatexEnvironment; 5],
            vec![Text, LatexEnvironment],
            vec![DrawerStart, LatexEnvironment, LatexEnvironment, DrawerEnd],
        ]
        .concat();
        assert_eq!(kinds(src), expected);
    }

    #[test]
    fn what_org_does_not_read_as_a_latex_environment_is_text() {
        let contents = [
            "\\begin{a}\n- b\n",
            "\\begin{a}\n\\end{b}\n",
            "\\begin{a}\n\\end{a} text\n",
            "\\begin{a b}\n\\end{a b}\n",
            "text \\begin{a}\n\\end{a}\n",
        ];
        assert_eq!(contents.map(kinds), [(); 5].map(|_| vec![Text, Text]));
        assert_eq!(
            kinds("\\begin{a}\n* H\n\\end{a}\n"),
            vec![Text, Heading { level: 1 }, Text]
        );
    }

    #[test]
    fn element_starts_group_headings_with_metadata_and_drawers() {
        let src = "* H\nSCHEDULED: x\n:PROPERTIES:\n:ID: 1\n:END:\n:LOGBOOK:\n- note\n:END:\n\
                   text\n:NOTES:\nx\n:END:\n* B\n";
        let expected = vec![0, 0, 0, 0, 0, 0, 0, 0, 8, 9, 9, 9, 12];
        assert_eq!(starts(src), expected);
    }

    #[test]
    fn element_starts_group_tables_and_blocks() {
        let src =
            "text\n| a |\n| b |\n#+BEGIN_SRC\ncode\n#+END_SRC\n#+BEGIN_SRC\n#+END_SRC\nafter\n";
        assert_eq!(starts(src), vec![0, 1, 1, 3, 3, 3, 6, 6, 8]);
    }

    #[test]
    fn element_starts_group_keywords_with_the_element_below() {
        let cases = [
            (
                "#+name: a\n#+CAPTION[b]: c\n| a |\n#+TBLFM: $1=1\n#+attr_html: :x 1\ntext\ntext\n",
                vec![0, 0, 0, 0, 4, 4, 6],
            ),
            (
                "#+NAME: a\n#+begin_quote\ntext\n#+end_quote\n",
                vec![0, 0, 2, 3],
            ),
            // Nothing below them to be part of.
            ("#+TITLE: a\ntext\n#+NAME: b\n\ntext\n", vec![0, 1, 2, 3, 4]),
            ("#+NAME: a\n# comment\n#+NAME: b\n* H\n", vec![0, 1, 2, 3]),
        ];
        assert_eq!(
            cases.each_ref().map(|(src, _)| starts(src)),
            cases.map(|(_, expected)| expected)
        );
    }

    #[test]
    fn element_starts_group_source_blocks_with_their_results() {
        let cases = [
            (
                "#+name: a\n#+begin_src sh\n#+end_src\n\n#+RESULTS:\n| a |\ntext\n",
                vec![0, 0, 0, 0, 0, 0, 6],
            ),
            (
                "#+begin_src sh\n#+end_src\n\n#+RESULTS:\n#+begin_src c\n#+end_src\n#+RESULTS:\n",
                vec![0; 7],
            ),
            ("#+call: a()\n\n#+RESULTS:\n: 3\n", vec![0; 4]),
            // They are not those of the block.
            (
                "#+begin_src sh\n#+end_src\n# comment\n#+RESULTS:\n| a |\n",
                vec![0, 0, 2, 3, 3],
            ),
        ];
        assert_eq!(
            cases.each_ref().map(|(src, _)| starts(src)),
            cases.map(|(_, expected)| expected)
        );
    }

    #[test]
    fn blocks_after_an_unclosed_one_are_recognized() {
        let content = "#+BEGIN_SRC\n#+BEGIN_EXAMPLE\n#+END_EXAMPLE\n#+BEGIN_SRC\n";
        assert_eq!(
            kinds(content),
            vec![
                LineKind::Directive,
                LineKind::BlockBoundary,
                LineKind::BlockBoundary,
                LineKind::Directive,
            ]
        );
    }

    #[test]
    fn drawer_after_unclosed_ones_is_recognized() {
        let content = ":a:\n:b:\n* H\n:c:\n:d:\n:END:\n:e:\n";
        assert_eq!(
            kinds(content),
            vec![
                LineKind::Text,
                LineKind::Text,
                LineKind::Heading { level: 1 },
                LineKind::DrawerStart,
                LineKind::Text,
                LineKind::DrawerEnd,
                LineKind::Text,
            ]
        );
    }

    /// Reading the rest of the file from each line would take minutes.
    #[test]
    fn large_unclosed_structures_are_classified_in_linear_time() {
        let line_count = 200_000;
        let results =
            [":drawer:\n", "#+BEGIN_SRC sh\n"].map(|line| kinds(&line.repeat(line_count)));
        assert_eq!(
            results,
            [LineKind::Text, LineKind::Directive].map(|kind| vec![kind; line_count])
        );
    }
}
