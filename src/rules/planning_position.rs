use super::Rule;
use crate::{
    document::Document,
    line_kind::{LineKind, PLANNING_KEYWORDS},
    violation::Violation,
};

/// ORG016 – The planning of a heading must be on the line right after it.
///
/// Anywhere else, even after a blank line, Org reads `SCHEDULED: <date>` as
/// plain text, without a warning: the task is not scheduled.
pub struct PlanningPosition;

/// Planning keyword starting the line, when a timestamp follows it. Without
/// one, the line is more likely a sentence about the keyword.
fn planning_keyword(line: &str) -> Option<&'static str> {
    let trimmed = line.trim_start();
    PLANNING_KEYWORDS.into_iter().find(|keyword| {
        trimmed
            .strip_prefix(keyword)
            .is_some_and(|value| value.trim_start().starts_with(['<', '[']))
    })
}

impl Rule for PlanningPosition {
    fn id(&self) -> &str {
        "ORG016"
    }
    fn description(&self) -> &str {
        "Planning must be on the line right after its heading"
    }

    fn check(&self, doc: &Document) -> Vec<Violation> {
        let line_kinds = doc.line_kinds();
        doc.lines
            .iter()
            .enumerate()
            .filter(|&(line_idx, _)| line_kinds[line_idx] == LineKind::Text)
            .filter_map(|(line_idx, line)| {
                let keyword = planning_keyword(line)?;
                let follows_planning =
                    line_idx > 0 && line_kinds[line_idx - 1] == LineKind::Planning;
                let expected_place = if follows_planning {
                    "on the same line as the planning above"
                } else {
                    "right after a heading"
                };
                let message = format!("{keyword} is ignored by Org unless {expected_place}");
                Some(Violation::new(self.id(), line_idx + 1, message))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn violations(src: &str) -> Vec<Violation> {
        PlanningPosition.check(&Document::from_content(src))
    }

    fn misplaced(line_no: usize, keyword: &str) -> Violation {
        Violation::new(
            "ORG016",
            line_no,
            format!("{keyword} is ignored by Org unless right after a heading"),
        )
    }

    #[test]
    fn planning_after_its_heading_is_accepted() {
        let content = "* TODO A\nSCHEDULED: <2026-12-22 Tue> DEADLINE: <2026-12-24 Thu>\n\
                       ** DONE B\n   CLOSED: [2026-12-22 Tue 10:00]\n";
        assert_eq!(violations(content), vec![]);
    }

    #[test]
    fn planning_away_from_its_heading_is_reported() {
        let content = concat!(
            "DEADLINE: <2026-12-20 Sun>\n",
            "* A\n",
            "\n",
            "SCHEDULED: <2026-12-22 Tue>\n",
            "* B\n",
            ":PROPERTIES:\n",
            ":ID: 1\n",
            ":END:\n",
            "  CLOSED:[2026-12-22 Tue]\n",
        );

        assert_eq!(
            violations(content),
            vec![
                misplaced(1, "DEADLINE:"),
                misplaced(4, "SCHEDULED:"),
                misplaced(9, "CLOSED:"),
            ]
        );
    }

    #[test]
    fn second_planning_line_is_reported() {
        let content = "* A\nSCHEDULED: <2026-12-22 Tue>\nDEADLINE: <2026-12-24 Thu>\n";

        let expected = Violation::new(
            "ORG016",
            3,
            "DEADLINE: is ignored by Org unless on the same line as the planning above",
        );
        assert_eq!(violations(content), vec![expected]);
    }

    #[test]
    fn mentions_and_code_are_not_planning() {
        let content = concat!(
            "* A\n",
            "\n",
            "SCHEDULED: means that the task starts that day.\n",
            "Write SCHEDULED: <2026-12-22 Tue> below the heading.\n",
            "scheduled: <2026-12-22 Tue>\n",
            "# DEADLINE: <2026-12-22 Tue>\n",
            "#+BEGIN_EXAMPLE\n",
            "SCHEDULED: <2026-12-22 Tue>\n",
            "#+END_EXAMPLE\n",
        );
        assert_eq!(violations(content), vec![]);
    }
}
