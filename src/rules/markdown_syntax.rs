use super::{FixStage, Fixable, Rule};
use crate::{
    document::Document,
    line_kind::LineKind,
    markdown::{find_fences, markdown_spans, Fence, MarkdownKind},
    noqa::NoqaMap,
    violation::Violation,
};

/// ORG019 – Markdown syntax must not be used in Org text.
///
/// It stays readable, so it easily goes unnoticed, but Org reads it otherwise:
/// links are not links, and the content of a fenced block is text. The fix
/// converts what has the same meaning in Org, and leaves the rest to the user.
pub struct MarkdownSyntax;

/// Lines where Org reads markup. Keywords, planning and properties hold data.
fn has_org_markup(kind: LineKind) -> bool {
    matches!(
        kind,
        LineKind::Text | LineKind::TableRow | LineKind::Heading { .. }
    )
}

fn is_in_fence(fences: &[Fence], line_idx: usize) -> bool {
    // The fences are sorted: only the last one started can hold the line.
    let next_position = fences.partition_point(|fence| fence.start_idx <= line_idx);
    next_position
        .checked_sub(1)
        .is_some_and(|position| fences[position].contains(line_idx))
}

/// The line with its convertible markup in Org, if it has any.
fn converted_line(line: &str) -> Option<String> {
    let mut converted = line.to_string();

    // From the right, so that the ranges still to process stay valid.
    for span in markdown_spans(line).into_iter().rev() {
        if let Some(org_form) = span.org_form {
            converted.replace_range(span.range, &org_form);
        }
    }

    (converted != line).then_some(converted)
}

impl Rule for MarkdownSyntax {
    fn id(&self) -> &str {
        "ORG019"
    }
    fn description(&self) -> &str {
        "Markdown links, bold and code blocks must be written in Org syntax"
    }

    fn check(&self, doc: &Document) -> Vec<Violation> {
        let line_kinds = doc.line_kinds();
        let fences = find_fences(&doc.lines, &line_kinds);

        let fence_violations = fences.iter().map(|fence| {
            let message = "Markdown code block: Org needs #+BEGIN_SRC and #+END_SRC";
            Violation::new(self.id(), fence.start_idx + 1, message)
        });
        let span_violations = doc
            .lines
            .iter()
            .enumerate()
            .filter(|&(line_idx, _)| {
                has_org_markup(line_kinds[line_idx]) && !is_in_fence(&fences, line_idx)
            })
            .flat_map(|(line_idx, line)| {
                markdown_spans(line).into_iter().map(move |span| {
                    let label = match span.kind {
                        MarkdownKind::Link => "link",
                        MarkdownKind::Image => "image",
                        MarkdownKind::Bold => "bold",
                    };
                    let message = format!("Markdown {label}: {}", &line[span.range]);
                    Violation::new(self.id(), line_idx + 1, message)
                })
            });

        let mut violations: Vec<Violation> = fence_violations.chain(span_violations).collect();
        violations.sort_by_key(|violation| violation.line);
        violations
    }

    fn as_fixable(&self) -> Option<&dyn Fixable> {
        Some(self)
    }
}

impl Fixable for MarkdownSyntax {
    fn stage(&self) -> FixStage {
        FixStage::Syntax
    }

    fn fix(&self, doc: &mut Document, noqa: &NoqaMap) -> usize {
        let line_kinds = doc.line_kinds();
        let fences = find_fences(&doc.lines, &line_kinds);
        let is_disabled = |line_idx: usize| noqa.is_disabled(self.id(), Some(line_idx + 1));
        let mut count = 0;

        for (line_idx, line) in doc.lines.iter_mut().enumerate() {
            if !has_org_markup(line_kinds[line_idx])
                || is_in_fence(&fences, line_idx)
                || is_disabled(line_idx)
            {
                continue;
            }

            if let Some(converted) = converted_line(line) {
                *line = converted;
                count += 1;
            }
        }

        for fence in fences.iter().filter(|fence| !is_disabled(fence.start_idx)) {
            // As many lines as before: the other indices stay valid.
            if let Some(org_lines) = fence.org_lines(&doc.lines, &line_kinds) {
                let line_range = fence.start_idx..fence.start_idx + org_lines.len();
                doc.lines[line_range].clone_from_slice(&org_lines);
                count += 1;
            }
        }

        count
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::{all_rules, fix_all, OfflineTitleResolver, RuleSettings};
    use std::sync::Arc;

    fn fixed(content: &str) -> (usize, String) {
        let mut document = Document::from_content(content);
        let noqa = NoqaMap::from_lines(&document.lines);
        let count = MarkdownSyntax.fix(&mut document, &noqa);
        (count, document.content())
    }

    #[test]
    fn markdown_is_reported() {
        let content = concat!(
            "* See [a](https://a.org)\n",
            "**Note**: ![b](b/c.org)\n",
            "```sh\n",
            "echo **x** [a](https://a.org)\n",
            "```\n",
            "# [a](https://a.org)\n",
            "#+BEGIN_SRC markdown\n",
            "[a](https://a.org)\n",
            "#+END_SRC\n",
        );

        let expected = vec![
            Violation::new("ORG019", 1, "Markdown link: [a](https://a.org)"),
            Violation::new("ORG019", 2, "Markdown bold: **Note**"),
            Violation::new("ORG019", 2, "Markdown image: [b](b/c.org)"),
            Violation::new(
                "ORG019",
                3,
                "Markdown code block: Org needs #+BEGIN_SRC and #+END_SRC",
            ),
        ];
        assert_eq!(
            MarkdownSyntax.check(&Document::from_content(content)),
            expected
        );
    }

    #[test]
    fn fix_converts_links_and_blocks() {
        let content = concat!(
            "See [a](https://a.org) and [b](https://b.org), **now**.\n",
            "- item\n",
            "  ```sh\n",
            "  ls *\n",
            "  * x\n",
            "  ```\n",
            "```\n",
            "text\n",
            "```\n",
        );

        let expected = concat!(
            "See [[https://a.org][a]] and [[https://b.org][b]], **now**.\n",
            "- item\n",
            "  #+BEGIN_SRC sh\n",
            "  ls *\n",
            "  ,* x\n",
            "  #+END_SRC\n",
            "#+BEGIN_EXAMPLE\n",
            "text\n",
            "#+END_EXAMPLE\n",
        );
        assert_eq!(fixed(content), (3, expected.to_string()));
    }

    #[test]
    fn fix_leaves_what_it_cannot_convert() {
        let content = concat!(
            "[a](#anchor) ![b](https://b.org/b.png) **c**\n",
            "[d](https://d.org) # noqa: ORG019\n",
            "```js {highlight}\nx\n```\n",
            "```org\n#+BEGIN_SRC sh\nls\n#+END_SRC\n```\n",
            "# noqa-next-line: ORG019\n```sh\nls\n```\n",
            "```sh\nunclosed\n",
        );
        assert_eq!(fixed(content), (0, content.to_string()));
    }

    /// Once converted, the code is safe from the other rules.
    #[test]
    fn fixing_all_rules_keeps_code_and_links_whole() {
        let content = "* H\n\n[a](https://a.org), [b](#b)\n\n```make\nall:\n\techo  \n\n\n```\n";
        let mut document = Document::from_content(content);
        let rules = all_rules(&RuleSettings::default(), Arc::new(OfflineTitleResolver));

        fix_all(&rules, &mut document);

        let expected = "* H\n\n[[https://a.org][a]], [b](#b)\n\n\
                        #+BEGIN_SRC make\nall:\n\techo  \n\n\n#+END_SRC\n";
        assert_eq!(document.content(), expected);
    }
}
