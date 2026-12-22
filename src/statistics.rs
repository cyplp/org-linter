//! Statistics cookies, `[1/3]` or `[33%]`, and what they should count.

use std::ops::Range;

use crate::heading::{cookie_length, heading_state, HeadingState, TodoKeywords};
use crate::inline_markup::{bracket_link_end, raw_markup_end};
use crate::line_kind::{property_drawers, property_key, property_value_start, LineKind};
use crate::plain_list::{checkbox, list_items, Checkbox};

/// Tasks or checkboxes, and how many of them are done.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Progress {
    pub done: usize,
    pub total: usize,
}

impl Progress {
    fn add(&mut self, is_done: bool) {
        self.total += 1;
        self.done += usize::from(is_done);
    }

    /// The cookie showing this progress, in the same form as `cookie`.
    pub fn to_cookie(self, cookie: &str) -> String {
        if cookie.ends_with("%]") {
            format!("[{}%]", 100 * self.done / self.total.max(1))
        } else {
            format!("[{}/{}]", self.done, self.total)
        }
    }
}

/// The statistics cookies of a line of Org text. What looks like one in a
/// link or in code is not.
///
/// ```
/// use org_linter::statistics::cookie_ranges;
///
/// assert_eq!(cookie_ranges("* Shopping [1/3] =[33%]="), [11..16]);
/// ```
pub fn cookie_ranges(line: &str) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mut pos = 0;

    while let Some(ch) = line[pos..].chars().next() {
        let skipped_end = bracket_link_end(line, pos).or_else(|| raw_markup_end(line, pos));
        if let Some(end) = skipped_end {
            pos = end;
            continue;
        }

        let length = if ch == '[' {
            cookie_length(&line[pos..])
        } else {
            0
        };
        if length > 0 {
            ranges.push(pos..pos + length);
            pos += length;
        } else {
            pos += ch.len_utf8();
        }
    }

    ranges
}

/// `COOKIE_DATA` property of a heading.
#[derive(Debug, Clone, Copy, Default)]
struct CookieData {
    counts_todo_only: bool,
    counts_checkboxes_only: bool,
    is_recursive: bool,
}

impl CookieData {
    fn parse(value: &str) -> Self {
        let has_word = |expected: &str| {
            value
                .split(|ch: char| !ch.is_alphanumeric())
                .any(|word| word.eq_ignore_ascii_case(expected))
        };
        Self {
            counts_todo_only: has_word("todo"),
            counts_checkboxes_only: has_word("checkbox"),
            is_recursive: has_word("recursive"),
        }
    }
}

/// What the cookies of a heading or of an item may count.
#[derive(Debug, Clone, Copy, Default)]
struct Counts {
    direct: Progress,
    all: Progress,
    /// The count depends on the configuration of Emacs, or on which line it
    /// updated last.
    is_uncertain: bool,
}

impl Counts {
    fn add(&mut self, is_done: bool, is_direct: bool) {
        self.all.add(is_done);
        if is_direct {
            self.direct.add(is_done);
        }
    }

    fn progress(&self, is_recursive: bool) -> Option<Progress> {
        let progress = if is_recursive { self.all } else { self.direct };
        // Without anything to count, `[1/2]` is more likely a part number.
        (!self.is_uncertain && progress.total > 0).then_some(progress)
    }
}

/// Heading of the document, with what is below it.
struct Section {
    line_idx: usize,
    level: usize,
    parent: Option<usize>,
    own_data: Option<CookieData>,
    /// Level of its direct children.
    child_level: Option<usize>,
    tasks: Counts,
    checkboxes: Counts,
}

/// For each line, what its statistics cookies should show. `None` for the
/// lines that are neither a heading nor the first one of an item, and where
/// the count is not known for sure.
///
/// ```
/// # use org_linter::document::Document;
/// use org_linter::statistics::{expected_progress, Progress};
///
/// let content = "* Shopping [/]\n- [X] bread\n- [ ] milk\n";
/// let document = Document::from_content(content);
///
/// let progress = expected_progress(&document.lines, &document.line_kinds());
/// assert_eq!(progress, [Some(Progress { done: 1, total: 2 }), None, None]);
/// ```
pub fn expected_progress(lines: &[String], kinds: &[LineKind]) -> Vec<Option<Progress>> {
    let mut expected = vec![None; lines.len()];
    let mut sections = read_sections(lines, kinds);
    count_tasks(&mut sections, lines, kinds);

    for (line_idx, counts, is_recursive) in count_checkboxes(&mut sections, lines, kinds) {
        expected[line_idx] = counts.progress(is_recursive);
    }

    let file_data = file_cookie_data(lines, kinds);
    for section in &sections {
        expected[section.line_idx] = section_progress(section, &sections, file_data);
    }

    expected
}

fn section_progress(
    section: &Section,
    sections: &[Section],
    file_data: Option<CookieData>,
) -> Option<Progress> {
    let own_data = section.own_data.unwrap_or_default();
    let checkboxes = if own_data.counts_todo_only {
        Counts::default()
    } else {
        section.checkboxes
    };
    let tasks = if own_data.counts_checkboxes_only {
        Counts::default()
    } else {
        section.tasks
    };

    // Emacs counts either, depending on what was changed last.
    let has_checkboxes = checkboxes.all.total > 0 || checkboxes.is_uncertain;
    let has_tasks = tasks.all.total > 0 || tasks.is_uncertain;
    match (has_checkboxes, has_tasks) {
        (true, false) => checkboxes.progress(own_data.is_recursive),
        (false, true) => tasks.progress(inherited_data(section, sections, file_data).is_recursive),
        _ => None,
    }
}

/// Only the recursion of tasks is inherited.
fn inherited_data(
    section: &Section,
    sections: &[Section],
    file_data: Option<CookieData>,
) -> CookieData {
    let mut current = Some(section);
    while let Some(ancestor) = current {
        if let Some(data) = ancestor.own_data {
            return data;
        }
        current = ancestor.parent.map(|parent_idx| &sections[parent_idx]);
    }
    file_data.unwrap_or_default()
}

fn read_sections(lines: &[String], kinds: &[LineKind]) -> Vec<Section> {
    let mut sections: Vec<Section> = Vec::new();
    // Headings around the current line, outermost first.
    let mut open_sections: Vec<usize> = Vec::new();

    for (line_idx, kind) in kinds.iter().enumerate() {
        let Some(level) = kind.heading_level() else {
            continue;
        };

        while open_sections
            .last()
            .is_some_and(|&idx| sections[idx].level >= level)
        {
            open_sections.pop();
        }
        let parent = open_sections.last().copied();
        open_sections.push(sections.len());
        sections.push(Section {
            line_idx,
            level,
            parent,
            own_data: None,
            child_level: None,
            tasks: Counts::default(),
            checkboxes: Counts::default(),
        });
    }

    for line_idx in property_drawers(kinds).into_iter().flatten() {
        let Some(data) = cookie_data(&lines[line_idx], kinds[line_idx]) else {
            continue;
        };
        if let Some(section_idx) = section_of(&sections, line_idx) {
            sections[section_idx].own_data.get_or_insert(data);
        }
    }

    sections
}

/// The section holding a line, below its heading.
fn section_of(sections: &[Section], line_idx: usize) -> Option<usize> {
    sections
        .partition_point(|section| section.line_idx <= line_idx)
        .checked_sub(1)
}

/// Value of the line, if it sets the `COOKIE_DATA` property in a drawer.
fn cookie_data(line: &str, kind: LineKind) -> Option<CookieData> {
    if kind != LineKind::Property || !property_key(line)?.eq_ignore_ascii_case("COOKIE_DATA") {
        return None;
    }
    property_value_start(line, kind).map(|start| CookieData::parse(&line[start..]))
}

/// `COOKIE_DATA` of the whole file, in its drawer or in a `#+PROPERTY:` line.
fn file_cookie_data(lines: &[String], kinds: &[LineKind]) -> Option<CookieData> {
    let first_heading_idx = kinds
        .iter()
        .position(|kind| kind.heading_level().is_some())
        .unwrap_or(kinds.len());
    let in_drawer = lines[..first_heading_idx]
        .iter()
        .zip(kinds)
        .find_map(|(line, kind)| cookie_data(line, *kind));

    in_drawer.or_else(|| {
        lines.iter().zip(kinds).find_map(|(line, kind)| {
            if *kind != LineKind::Directive {
                return None;
            }
            let value_start = property_value_start(line, *kind)?;
            let key = line[..value_start].split_whitespace().last()?;
            key.eq_ignore_ascii_case("COOKIE_DATA")
                .then(|| CookieData::parse(&line[value_start..]))
        })
    })
}

fn count_tasks(sections: &mut [Section], lines: &[String], kinds: &[LineKind]) {
    let keywords = TodoKeywords::of_lines(lines, kinds);

    for section_idx in 0..sections.len() {
        let Section {
            line_idx,
            level,
            parent,
            own_data,
            ..
        } = sections[section_idx];
        let state = heading_state(&lines[line_idx], &keywords);
        // Once one of them is updated, Emacs counts everything above it too.
        let imposes_recursion = own_data.is_some_and(|data| data.is_recursive);

        let mut ancestor_idx = parent;
        while let Some(idx) = ancestor_idx {
            let ancestor = &mut sections[idx];
            let is_direct = Some(idx) == parent;

            match state {
                HeadingState::Plain => {}
                HeadingState::MaybeTask => ancestor.tasks.is_uncertain = true,
                HeadingState::Todo | HeadingState::Done => {
                    let is_done = state == HeadingState::Done;
                    ancestor.tasks.add(is_done, is_direct);
                }
            }

            // Emacs counts the children of the level that it updated last.
            if is_direct && *ancestor.child_level.get_or_insert(level) != level {
                ancestor.tasks.is_uncertain = true;
            }

            let is_recursive = ancestor.own_data.is_some_and(|data| data.is_recursive);
            if imposes_recursion && !is_recursive {
                ancestor.tasks.is_uncertain = true;
            }
            ancestor_idx = ancestor.parent;
        }
    }
}

/// Count the checkboxes of each section, and return those of each item, with
/// whether its cookies count the whole tree below it.
fn count_checkboxes(
    sections: &mut [Section],
    lines: &[String],
    kinds: &[LineKind],
) -> Vec<(usize, Counts, bool)> {
    let items = list_items(lines, kinds);
    let mut item_counts = vec![Counts::default(); items.len()];

    for item in &items {
        // Emacs gives such lists a structure of its own.
        let is_uncertain = item.is_misaligned || item.block_holder.is_some();
        let checkbox = checkbox(&lines[item.line_idx]);
        let is_done = checkbox == Some(Checkbox::Checked);

        let mut ancestor_idx = item.parent.or(item.block_holder);
        while let Some(idx) = ancestor_idx {
            let counts = &mut item_counts[idx];
            counts.is_uncertain |= is_uncertain;
            if checkbox.is_some() {
                counts.add(is_done, Some(idx) == item.parent);
            }
            ancestor_idx = items[idx].parent.or(items[idx].block_holder);
        }

        if let Some(section_idx) = section_of(sections, item.line_idx) {
            let counts = &mut sections[section_idx].checkboxes;
            counts.is_uncertain |= is_uncertain;
            if checkbox.is_some() {
                counts.add(is_done, item.parent.is_none());
            }
        }
    }

    items
        .iter()
        .zip(item_counts)
        .map(|(item, mut counts)| {
            let data = section_of(sections, item.line_idx)
                .and_then(|section_idx| sections[section_idx].own_data)
                .unwrap_or_default();
            // Emacs then leaves the checkboxes of the section alone.
            counts.is_uncertain |= data.counts_todo_only;
            (item.line_idx, counts, data.is_recursive)
        })
        .collect()
}
