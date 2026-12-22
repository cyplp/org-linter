use std::collections::HashMap;

use super::{FixStage, Fixable, Rule};
use crate::{
    document::Document,
    noqa::NoqaMap,
    plain_list::{bullet, list_items},
    violation::Violation,
};

/// Ends of the bullets of ordered lists: `1.` and `1)`.
const NUMBER_ENDINGS: [char; 2] = ['.', ')'];

/// ORG029 – The items of a list must all have the bullet of the first one.
///
/// Org gives a list the type of its first item, and ignores the other bullets:
/// mixing them shows a difference that the export does not have. A nested list
/// may have its own bullet.
pub struct ListBullets;

/// Item whose bullet is not that of the first one of its list.
struct OddItem<'line> {
    line_idx: usize,
    bullet: &'line str,
    first_line_idx: usize,
    first_bullet: &'line str,
}

impl OddItem<'_> {
    /// The bullet that the item should have. `None` when only its author can
    /// tell: a number among dashes may start another list.
    fn expected_bullet(&self) -> Option<String> {
        match (number(self.bullet), number(self.first_bullet)) {
            (None, None) => Some(self.first_bullet.to_string()),
            (Some(number), Some(first_number)) => {
                Some(number.to_string() + &self.first_bullet[first_number.len()..])
            }
            _ => None,
        }
    }
}

/// `12` in `12.`, for the bullet of an ordered list.
fn number(bullet: &str) -> Option<&str> {
    bullet.strip_suffix(NUMBER_ENDINGS)
}

/// Whether both bullets are of the same kind, whatever the number they show.
fn has_same_style(bullet: &str, other: &str) -> bool {
    match (number(bullet), number(other)) {
        (None, None) => bullet == other,
        (Some(number), Some(other_number)) => bullet[number.len()..] == other[other_number.len()..],
        _ => false,
    }
}

fn odd_items(doc: &Document) -> Vec<OddItem<'_>> {
    // For the last item read of each list, the first one of that list.
    let mut first_line_idxs: HashMap<usize, usize> = HashMap::new();
    let mut odd_items = Vec::new();

    for item in list_items(&doc.lines, &doc.line_kinds()) {
        let first_line_idx = item
            .previous_line_idx
            .and_then(|previous_line_idx| first_line_idxs.remove(&previous_line_idx))
            .unwrap_or(item.line_idx);
        first_line_idxs.insert(item.line_idx, first_line_idx);

        let bullets = bullet(&doc.lines[item.line_idx]).zip(bullet(&doc.lines[first_line_idx]));
        if let Some((bullet, first_bullet)) =
            bullets.filter(|(bullet, first_bullet)| !has_same_style(bullet, first_bullet))
        {
            odd_items.push(OddItem {
                line_idx: item.line_idx,
                bullet,
                first_line_idx,
                first_bullet,
            });
        }
    }

    odd_items
}

impl Rule for ListBullets {
    fn id(&self) -> &str {
        "ORG029"
    }
    fn description(&self) -> &str {
        "Items of a list must all have the same bullet"
    }

    fn check(&self, doc: &Document) -> Vec<Violation> {
        odd_items(doc)
            .into_iter()
            .map(|item| {
                let message = format!(
                    "Bullet {} in a list starting with {} on line {}",
                    item.bullet,
                    item.first_bullet,
                    item.first_line_idx + 1
                );
                Violation::new(self.id(), item.line_idx + 1, message)
            })
            .collect()
    }

    fn is_enabled_by_default(&self) -> bool {
        false
    }

    fn as_fixable(&self) -> Option<&dyn Fixable> {
        Some(self)
    }
}

impl Fixable for ListBullets {
    fn stage(&self) -> FixStage {
        FixStage::Content
    }

    fn fix(&self, doc: &mut Document, noqa: &NoqaMap) -> usize {
        let replacements: Vec<(usize, String)> = odd_items(doc)
            .into_iter()
            .filter(|item| !noqa.is_disabled(self.id(), Some(item.line_idx + 1)))
            .filter_map(|item| Some((item.line_idx, item.expected_bullet()?)))
            .collect();

        for (line_idx, expected_bullet) in &replacements {
            // Both bullets have the same length: the text of the item stays
            // aligned.
            let line = &mut doc.lines[*line_idx];
            let start = line.len() - line.trim_start().len();
            line.replace_range(start..start + expected_bullet.len(), expected_bullet);
        }

        replacements.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixed(content: &str) -> (usize, String) {
        let mut document = Document::from_content(content);
        let noqa = NoqaMap::from_lines(&document.lines);
        let count = ListBullets.fix(&mut document, &noqa);
        (count, document.content())
    }

    #[test]
    fn mixed_bullets_are_reported() {
        let content = "- a\n+ b\n  1) c\n  2. d\n- e\n1. f\n";

        let expected = vec![
            Violation::new("ORG029", 2, "Bullet + in a list starting with - on line 1"),
            Violation::new(
                "ORG029",
                4,
                "Bullet 2. in a list starting with 1) on line 3",
            ),
            Violation::new("ORG029", 6, "Bullet 1. in a list starting with - on line 1"),
        ];
        assert_eq!(
            ListBullets.check(&Document::from_content(content)),
            expected
        );
    }

    #[test]
    fn fix_gives_the_bullet_of_the_first_item() {
        let content = concat!(
            "+ a\n- [X] b\n  text\n+ c\n- d\n\n",
            "text\n\n",
            " * e\n - f :: g\n + h\n\n",
            "text\n\n",
            "1) i\n10. j\n    text\n",
        );
        let expected = concat!(
            "+ a\n+ [X] b\n  text\n+ c\n+ d\n\n",
            "text\n\n",
            " * e\n * f :: g\n * h\n\n",
            "text\n\n",
            "1) i\n10) j\n    text\n",
        );
        assert_eq!(fixed(content), (5, expected.to_string()));
    }

    #[test]
    fn fix_leaves_a_number_among_dashes() {
        let content = "- a\n1. b\n\ntext\n\n1. c\n- d\n";
        assert_eq!(fixed(content), (0, content.to_string()));
    }

    #[test]
    fn other_lists_may_have_other_bullets() {
        let contents = [
            // Nested, then separated by text, by two blank lines.
            "- a\n  + b\n    1. c\n    2. d\n  + e\n- f\n\ntext\n+ g\n\n\n- h\n",
            // In a block, and after a heading.
            "- a\n  #+begin_quote\n  + b\n  #+end_quote\n- c\n* H\n+ d\n",
            // Text for Org: a no-break space does not end a bullet.
            "- a\n+\u{a0}b\n",
        ];
        let violations =
            contents.map(|content| ListBullets.check(&Document::from_content(content)));
        assert_eq!(violations, [vec![], vec![], vec![]]);
    }

    #[test]
    fn fix_respects_noqa() {
        // Not indented, the comment would end the list.
        let content = "- a\n  # noqa-next-line: ORG029\n+ b\n";
        assert_eq!(fixed(content), (0, content.to_string()));
    }
}
