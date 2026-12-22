use super::{FixStage, Fixable, Rule};
use crate::{
    document::Document,
    line_kind::{property_value_start, LineKind},
    noqa::NoqaMap,
    timestamp::{timestamp_problems, TimestampProblem},
    violation::Violation,
};

/// ORG018 – Timestamps must hold a date and a time that exist, and the name of
/// the right day.
///
/// The fix trusts the date, as Org does, and corrects the name of the day. It
/// leaves impossible dates to the user, who alone knows the right one, and
/// property values, which Org returns as written.
pub struct TimestampValidity;

/// Lines where Org reads timestamps, comments and code excluded.
fn has_org_timestamps(kind: LineKind) -> bool {
    !kind.is_verbatim() && !kind.is_comment()
}

fn message(problem: TimestampProblem, line: &str) -> String {
    match problem {
        TimestampProblem::ImpossibleDate { date } => format!("Invalid date: {date}"),
        TimestampProblem::ImpossibleTime { time } => format!("Invalid time: {time}"),
        TimestampProblem::WrongDayName {
            range,
            date,
            expected,
        } => format!("Wrong day name: {date} is {expected}, not {}", &line[range]),
    }
}

/// The line with the right day names, if some are wrong.
fn with_right_day_names(line: &str) -> Option<String> {
    let mut fixed = line.to_string();

    // From the right, so that the ranges still to process stay valid.
    for problem in timestamp_problems(line).into_iter().rev() {
        if let TimestampProblem::WrongDayName {
            range, expected, ..
        } = problem
        {
            fixed.replace_range(range, &expected);
        }
    }

    (fixed != line).then_some(fixed)
}

impl Rule for TimestampValidity {
    fn id(&self) -> &str {
        "ORG018"
    }
    fn description(&self) -> &str {
        "Timestamps must hold an existing date and time, and the right day name"
    }

    fn check(&self, doc: &Document) -> Vec<Violation> {
        let line_kinds = doc.line_kinds();
        doc.lines
            .iter()
            .enumerate()
            .filter(|&(line_idx, _)| has_org_timestamps(line_kinds[line_idx]))
            .flat_map(|(line_idx, line)| {
                timestamp_problems(line).into_iter().map(move |problem| {
                    Violation::new(self.id(), line_idx + 1, message(problem, line))
                })
            })
            .collect()
    }

    fn as_fixable(&self) -> Option<&dyn Fixable> {
        Some(self)
    }
}

impl Fixable for TimestampValidity {
    fn stage(&self) -> FixStage {
        FixStage::Content
    }

    fn fix(&self, doc: &mut Document, noqa: &NoqaMap) -> usize {
        let line_kinds = doc.line_kinds();
        let mut count = 0;

        for (line_idx, line) in doc.lines.iter_mut().enumerate() {
            let kind = line_kinds[line_idx];
            let is_property = property_value_start(line, kind).is_some();
            if !has_org_timestamps(kind)
                || is_property
                || noqa.is_disabled(self.id(), Some(line_idx + 1))
            {
                continue;
            }

            if let Some(fixed) = with_right_day_names(line) {
                *line = fixed;
                count += 1;
            }
        }

        count
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_timestamps_are_reported() {
        let content = concat!(
            "* H <2026-02-30>\n",
            "SCHEDULED: <2026-12-22 Mon> DEADLINE: <2026-12-24 Thu 25:00>\n",
            ":PROPERTIES:\n",
            ":CREATED: [2026-12-22 lun.]\n",
            ":END:\n",
            "| <2026-12-22 Tue> |\n",
        );

        let expected = vec![
            Violation::new("ORG018", 1, "Invalid date: 2026-02-30"),
            Violation::new("ORG018", 2, "Wrong day name: 2026-12-22 is Tue, not Mon"),
            Violation::new("ORG018", 2, "Invalid time: 25:00"),
            Violation::new("ORG018", 4, "Wrong day name: 2026-12-22 is mar., not lun."),
        ];
        assert_eq!(
            TimestampValidity.check(&Document::from_content(content)),
            expected
        );
    }

    #[test]
    fn code_and_comments_are_ignored() {
        let content = "# <2026-02-30>\n#+BEGIN_SRC org\n<2026-02-30>\n#+END_SRC\n";
        assert_eq!(
            TimestampValidity.check(&Document::from_content(content)),
            vec![]
        );
    }

    #[test]
    fn fix_corrects_day_names_only() {
        let content = concat!(
            "#+DATE: <2026-12-22 lundi>\n",
            "#+PROPERTY: CREATED [2026-12-22 Mon]\n",
            "* H\n",
            ":PROPERTIES:\n",
            ":CREATED: [2026-12-22 Mon]\n",
            ":END:\n",
            "é <2026-12-22 Mon 10:00>--<2026-12-23 Mon> <2026-02-30 Mon>\n",
            "<2026-12-22 Mon> # noqa: ORG018\n",
        );
        let mut document = Document::from_content(content);
        let noqa = NoqaMap::from_lines(&document.lines);

        let fix_count = TimestampValidity.fix(&mut document, &noqa);

        let expected = content.replace("22 lundi", "22 mardi").replace(
            "22 Mon 10:00>--<2026-12-23 Mon",
            "22 Tue 10:00>--<2026-12-23 Wed",
        );
        assert_eq!((fix_count, document.content()), (2, expected));
    }
}
