//! Plain lists of an Org document, delimited as `org-element` does.

use crate::line_kind::LineKind;

/// Columns between two tab stops: Org documents use a `tab-width` of 8.
const TAB_WIDTH: usize = 8;

/// Consecutive blank lines that end every open list.
const LIST_END_BLANK_LINES: usize = 2;

/// Item that the lines indented deeper than its bullet belong to.
struct OpenItem {
    line_idx: usize,
    indent: usize,
    /// Position among the items of the document.
    item_idx: usize,
}

/// Item of a plain list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListItem {
    pub line_idx: usize,
    /// Position, among the items of the document, of the one holding it.
    pub parent: Option<usize>,
    /// Line of the item before it in the same list.
    pub previous_line_idx: Option<usize>,
    /// Less indented than the item before it, without being at the level of
    /// another one: how Org reads such a list is hard to tell.
    pub is_misaligned: bool,
    /// Position of the item holding the block or the drawer it is in.
    pub block_holder: Option<usize>,
}

/// State of the checkbox of an item. Org only knows an uppercase `[X]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Checkbox {
    Checked,
    Unchecked,
}

/// Lines whose lists are read on their own: the document, or the content of
/// a block, whose indentation says nothing about the lists around it.
struct Scope {
    end_idx: usize,
    open_items: Vec<OpenItem>,
    blank_count: usize,
    /// Item holding the block that this scope is the content of.
    holder: Option<usize>,
}

impl Scope {
    fn ending_at(end_idx: usize, holder: Option<usize>) -> Self {
        Self {
            end_idx,
            open_items: vec![],
            blank_count: 0,
            holder,
        }
    }

    fn read_blank_line(&mut self) {
        self.blank_count += 1;
        if self.blank_count == LIST_END_BLANK_LINES {
            self.open_items.clear();
        }
    }

    /// Close the items that a line indented by `indent` columns ends, and
    /// return the last one closed: the least indented.
    fn read_text_line(&mut self, indent: usize) -> Option<OpenItem> {
        self.blank_count = 0;
        let kept_count = self
            .open_items
            .iter()
            .take_while(|item| item.indent < indent)
            .count();
        self.open_items.drain(kept_count..).next()
    }
}

/// For each line starting a list item, the line starting the previous item
/// of the same list. `None` for the first item of a list and for the lines
/// that start no item.
///
/// ```
/// # use org_linter::document::Document;
/// use org_linter::plain_list::previous_items;
///
/// let content = "- one\n  text\n- two\n";
/// let document = Document::from_content(content);
///
/// assert_eq!(
///     previous_items(&document.lines, &document.line_kinds()),
///     [None, None, Some(0)]
/// );
/// ```
pub fn previous_items(lines: &[String], kinds: &[LineKind]) -> Vec<Option<usize>> {
    let mut previous = vec![None; lines.len()];
    for item in list_items(lines, kinds) {
        previous[item.line_idx] = item.previous_line_idx;
    }
    previous
}

/// The items of the plain lists of a document, in its order.
///
/// ```
/// # use org_linter::document::Document;
/// use org_linter::plain_list::list_items;
///
/// let content = "- one\n  - nested\n- two\n";
/// let document = Document::from_content(content);
///
/// let parents: Vec<Option<usize>> = list_items(&document.lines, &document.line_kinds())
///     .iter()
///     .map(|item| item.parent)
///     .collect();
/// assert_eq!(parents, [None, Some(0), None]);
/// ```
pub fn list_items(lines: &[String], kinds: &[LineKind]) -> Vec<ListItem> {
    let mut items: Vec<ListItem> = Vec::new();
    let mut scopes = vec![Scope::ending_at(lines.len(), None)];

    for (line_idx, line) in lines.iter().enumerate() {
        // The end line of a block does not end the item holding the block,
        // whatever its indentation.
        if scopes.len() > 1 && scopes.last().is_some_and(|scope| scope.end_idx == line_idx) {
            scopes.pop();
            continue;
        }

        if kinds[line_idx].heading_level().is_some() {
            scopes = vec![Scope::ending_at(lines.len(), None)];
            continue;
        }

        let Some(scope) = scopes.last_mut() else {
            continue;
        };

        if line.trim().is_empty() {
            scope.read_blank_line();
            continue;
        }

        let indent = indent_width(line);
        let closed_item = scope.read_text_line(indent);
        if kinds[line_idx] == LineKind::Text && bullet(line).is_some() {
            let is_misaligned = closed_item
                .as_ref()
                .is_some_and(|item| item.indent != indent);
            let previous_item = closed_item.filter(|item| item.indent == indent);
            let item_idx = items.len();
            items.push(ListItem {
                line_idx,
                parent: scope.open_items.last().map(|item| item.item_idx),
                previous_line_idx: previous_item.map(|item| item.line_idx),
                is_misaligned,
                block_holder: scope.holder,
            });
            scope.open_items.push(OpenItem {
                line_idx,
                indent,
                item_idx,
            });
        }

        let scope_end_idx = scope.end_idx;
        if let Some(end_idx) = container_end(lines, kinds, line_idx, scope_end_idx) {
            let holder = scope
                .open_items
                .last()
                .map(|item| item.item_idx)
                .or(scope.holder);
            scopes.push(Scope::ending_at(end_idx, holder));
        }
    }

    items
}

/// The checkbox of the item starting on `line`, after its bullet and the
/// number it may set (`[@5]`).
///
/// ```
/// use org_linter::plain_list::{checkbox, Checkbox};
///
/// let states = ["- [X] a", "1. [@5] [-] b", "- c"].map(checkbox);
/// assert_eq!(states, [Some(Checkbox::Checked), Some(Checkbox::Unchecked), None]);
/// ```
pub fn checkbox(line: &str) -> Option<Checkbox> {
    let after_bullet = line.trim_start().strip_prefix(bullet(line)?)?.trim_start();
    let content = match after_bullet.strip_prefix("[@") {
        Some(counter) => counter.split_once(']')?.1.trim_start(),
        None => after_bullet,
    };

    if content.starts_with("[X]") {
        Some(Checkbox::Checked)
    } else {
        ["[ ]", "[-]", "[x]"]
            .iter()
            .any(|unchecked| content.starts_with(unchecked))
            .then_some(Checkbox::Unchecked)
    }
}

/// Column where the text of the item starting on `line` starts, a single
/// space after its bullet.
///
/// ```
/// use org_linter::plain_list::item_content_indent;
///
/// let indents = ["- item", "  10. item"].map(item_content_indent);
/// assert_eq!(indents, [2, 6]);
/// ```
pub fn item_content_indent(line: &str) -> usize {
    indent_width(line) + bullet(line).map_or(0, |bullet| bullet.len() + 1)
}

/// Column of the first character of `line` that is not blank.
///
/// ```
/// use org_linter::plain_list::indent_width;
///
/// // A tab goes to the next multiple of 8.
/// let widths = ["text", "  text", "  \ttext"].map(indent_width);
/// assert_eq!(widths, [0, 2, 8]);
/// ```
pub fn indent_width(line: &str) -> usize {
    line.chars()
        .take_while(|ch| ch.is_whitespace())
        .fold(0, |column, ch| match ch {
            '\t' => (column / TAB_WIDTH + 1) * TAB_WIDTH,
            _ => column + 1,
        })
}

/// Bullet of the item starting on `line`, as `org-item-re` reads it: `-`,
/// `+`, `1.`, `1)`, or `*` when indented (it is a heading otherwise).
pub(crate) fn bullet(line: &str) -> Option<&str> {
    // Org only knows these two blanks here, not the no-break space.
    let first_word = line
        .trim_start_matches([' ', '\t'])
        .split([' ', '\t'])
        .next()?;
    let is_bullet = match first_word {
        "-" | "+" => true,
        "*" => line.starts_with([' ', '\t']),
        _ => first_word.strip_suffix(['.', ')']).is_some_and(|number| {
            !number.is_empty() && number.chars().all(|digit| digit.is_ascii_digit())
        }),
    };
    is_bullet.then_some(first_word)
}

/// Last line of the block or drawer starting at `start_idx`, if any starts
/// there and ends before `limit_idx`.
fn container_end(
    lines: &[String],
    kinds: &[LineKind],
    start_idx: usize,
    limit_idx: usize,
) -> Option<usize> {
    let end_marker = if kinds[start_idx].opens_drawer() {
        ":END:".to_string()
    } else {
        block_end_marker(&lines[start_idx])?
    };

    (start_idx + 1..limit_idx)
        .take_while(|&idx| kinds[idx].heading_level().is_none())
        .find(|&idx| lines[idx].trim().eq_ignore_ascii_case(&end_marker))
}

/// `#+END_X` for a `#+BEGIN_X` line, `#+END:` for the `#+BEGIN:` line of a
/// dynamic block.
fn block_end_marker(line: &str) -> Option<String> {
    let upper = line.trim().to_ascii_uppercase();
    let suffix = upper.strip_prefix("#+BEGIN")?;
    if suffix.starts_with(':') {
        return Some("#+END:".to_string());
    }

    let name = suffix
        .strip_prefix('_')?
        .split(char::is_whitespace)
        .next()?;
    (!name.is_empty()).then(|| format!("#+END_{name}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::line_kind::classify_lines;

    fn previous_items_of(content: &str) -> Vec<Option<usize>> {
        let lines: Vec<String> = content.lines().map(str::to_string).collect();
        previous_items(&lines, &classify_lines(&lines))
    }

    #[test]
    fn every_kind_of_bullet_starts_an_item() {
        let content = " - a\n + b\n 1. c\n 2) d\n * e\n -\n";

        let expected = vec![None, Some(0), Some(1), Some(2), Some(3), Some(4)];
        assert_eq!(previous_items_of(content), expected);
    }

    #[test]
    fn text_looking_like_a_bullet_starts_no_item() {
        let content = "- a\n-b\n- c\n1.5 d\n. e\n";

        assert_eq!(previous_items_of(content), vec![None; 5]);
    }

    #[test]
    fn nested_items_follow_the_items_of_their_list() {
        let content = "- a\n  - b\n    - c\n  - d\n- e\n  - f\n";

        let expected = vec![None, None, None, Some(1), Some(0), None];
        assert_eq!(previous_items_of(content), expected);
    }

    #[test]
    fn one_blank_line_does_not_end_a_list() {
        let content = "- a\n\n- b\n\n\n- c\n* H\n- d\n";

        let expected = vec![None, None, Some(0), None, None, None, None, None];
        assert_eq!(previous_items_of(content), expected);
    }

    #[test]
    fn indentation_inside_a_container_does_not_end_the_list() {
        let contents = [
            "- a\n  #+begin_src sh\n- x\n\n\n#+end_src\n- b\n",
            "- a\n  #+begin_quote\ny\n\n\n#+end_quote\n- b\n",
            "- a\n  #+begin: clocktable\ny\n\n\n#+end:\n- b\n",
            "- a\n  :LOGBOOK:\ny\n\n\n:END:\n- b\n",
        ];

        let results = contents.map(previous_items_of);

        let expected = vec![None, None, None, None, None, None, Some(0)];
        assert_eq!(results, [(); 4].map(|_| expected.clone()));
    }

    #[test]
    fn container_at_the_bullet_column_ends_the_list() {
        let content = "- a\n#+begin_quote\n- x\n- y\n#+end_quote\n- b\n";

        let expected = vec![None, None, None, Some(2), None, None];
        assert_eq!(previous_items_of(content), expected);
    }

    #[test]
    fn tabs_count_as_eight_columns() {
        let content = "\t- a\n        - b\n";

        assert_eq!(previous_items_of(content), vec![None, Some(0)]);
    }
}
