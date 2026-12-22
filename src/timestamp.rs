//! Timestamps of Org text, such as `<2026-12-22 Tue 10:00>`, and what a
//! calendar says about them.

use std::ops::Range;

use crate::inline_markup::{bracket_link_end, raw_markup_end};

/// Length of `YYYY-MM-DD`.
const DATE_LENGTH: usize = 10;

/// Names of the days, from Sunday. Emacs writes them in the language of the
/// system. Those of an unknown language are not checked.
const DAY_NAMES: [[&str; 7]; 4] = [
    ["sun", "mon", "tue", "wed", "thu", "fri", "sat"],
    [
        "sunday",
        "monday",
        "tuesday",
        "wednesday",
        "thursday",
        "friday",
        "saturday",
    ],
    ["dim", "lun", "mar", "mer", "jeu", "ven", "sam"],
    [
        "dimanche", "lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi",
    ],
];

/// What is wrong with a timestamp. Org accepts them all, and shifts the
/// impossible ones: it reads February 30 as March 2.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TimestampProblem {
    ImpossibleDate {
        date: String,
    },
    ImpossibleTime {
        time: String,
    },
    WrongDayName {
        /// Where the name is in the line.
        range: Range<usize>,
        date: String,
        /// Name of the right day, in the same language and form.
        expected: String,
    },
}

/// The problems of the timestamps of a line of Org text, from left to right.
///
/// ```
/// use org_linter::timestamp::{timestamp_problems, TimestampProblem};
///
/// let expected = TimestampProblem::WrongDayName {
///     range: 12..15,
///     date: "2026-12-22".to_string(),
///     expected: "Tue".to_string(),
/// };
/// assert_eq!(timestamp_problems("<2026-12-22 Mon>"), [expected]);
/// ```
pub fn timestamp_problems(line: &str) -> Vec<TimestampProblem> {
    timestamp_contents(line)
        .into_iter()
        .flat_map(|content| content_problems(line, content))
        .collect()
}

/// What the timestamps of a line hold between their brackets. Those in links
/// and in code are not timestamps for Org.
fn timestamp_contents(line: &str) -> Vec<Range<usize>> {
    let mut contents = Vec::new();
    let mut pos = 0;

    while let Some(ch) = line[pos..].chars().next() {
        let skipped_end = bracket_link_end(line, pos).or_else(|| raw_markup_end(line, pos));
        if let Some(end) = skipped_end {
            pos = end;
            continue;
        }

        pos += ch.len_utf8();
        if !matches!(ch, '<' | '[') {
            continue;
        }

        if let Some(length) = timestamp_length(&line[pos..]) {
            contents.push(pos..pos + length);
            pos += length;
        }
    }

    contents
}

/// Length of the timestamp content starting `text`, closing bracket excluded:
/// a date alone, or followed by a space and anything else. Org lets `<` be
/// closed by `]`.
fn timestamp_length(text: &str) -> Option<usize> {
    let has_date = text.len() > DATE_LENGTH
        && text
            .bytes()
            .take(DATE_LENGTH)
            .enumerate()
            .all(|(idx, byte)| {
                if matches!(idx, 4 | 7) {
                    byte == b'-'
                } else {
                    byte.is_ascii_digit()
                }
            });
    if !has_date || !text[DATE_LENGTH..].starts_with([' ', '>', ']']) {
        return None;
    }
    text.find(['>', ']'])
}

fn content_problems(line: &str, content: Range<usize>) -> Vec<TimestampProblem> {
    let (date, rest) = line[content.clone()].split_at(DATE_LENGTH);
    let mut problems = Vec::new();

    match weekday(date) {
        None => problems.push(TimestampProblem::ImpossibleDate {
            date: date.to_string(),
        }),
        Some(weekday) => {
            let name = rest.split_whitespace().next().unwrap_or_default();
            if let Some(expected) = corrected_day_name(name, weekday) {
                let blank_length = rest.len() - rest.trim_start().len();
                let name_start = content.start + DATE_LENGTH + blank_length;
                problems.push(TimestampProblem::WrongDayName {
                    range: name_start..name_start + name.len(),
                    date: date.to_string(),
                    expected,
                });
            }
        }
    }

    problems.extend(
        rest.split_whitespace()
            .filter(|word| is_impossible_time(word))
            .map(|word| TimestampProblem::ImpossibleTime {
                time: word.to_string(),
            }),
    );
    problems
}

/// Day of the week of a `YYYY-MM-DD` date, from 0 for Sunday. `None` when the
/// date does not exist.
fn weekday(date: &str) -> Option<usize> {
    let mut numbers = date.split('-').map(|number| number.parse::<usize>().ok());
    let (year, month, day) = (numbers.next()??, numbers.next()??, numbers.next()??);
    if !(1..=12).contains(&month) || !(1..=days_in_month(year, month)).contains(&day) {
        return None;
    }

    // Zeller-like formula of Tomohiko Sakamoto: the year starts in March, so
    // that a leap day only shifts the dates after it.
    const MONTH_SHIFTS: [usize; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    // The calendar repeats every 400 years: this keeps year 0 above zero.
    let shifted_year = year + 400 - usize::from(month < 3);
    let leap_days = shifted_year / 4 - shifted_year / 100 + shifted_year / 400;
    Some((shifted_year + leap_days + MONTH_SHIFTS[month - 1] + day) % 7)
}

fn days_in_month(year: usize, month: usize) -> usize {
    let is_leap_year =
        year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    match month {
        2 if is_leap_year => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// The name of `weekday` written like `name`, if `name` is that of another
/// day in a known language.
fn corrected_day_name(name: &str, weekday: usize) -> Option<String> {
    // French abbreviations end with a period: `mar.`.
    let (word, period) = match name.strip_suffix('.') {
        Some(word) => (word, "."),
        None => (name, ""),
    };
    let lowercase_word = word.to_lowercase();
    let language = DAY_NAMES
        .iter()
        .find(|names| names.contains(&lowercase_word.as_str()))?;

    let expected = language[weekday];
    if lowercase_word == expected {
        return None;
    }

    let is_capitalized = word.starts_with(char::is_uppercase);
    let expected = if is_capitalized {
        expected[..1].to_uppercase() + &expected[1..]
    } else {
        expected.to_string()
    };
    Some(expected + period)
}

/// Whether `word` is a time, or a range of times, that no clock shows.
/// `24:00` is accepted: it is a usual way to write the end of a day.
fn is_impossible_time(word: &str) -> bool {
    let times: Option<Vec<(usize, usize)>> = word.split('-').map(parse_time).collect();
    times.is_some_and(|times| {
        times
            .into_iter()
            .any(|(hour, minute)| minute > 59 || hour > 24 || (hour == 24 && minute > 0))
    })
}

/// Hour and minute of `H:MM` or `HH:MM`.
fn parse_time(text: &str) -> Option<(usize, usize)> {
    let (hour, minute) = text.split_once(':')?;
    let has_digits = |number: &str| number.bytes().all(|byte| byte.is_ascii_digit());
    let is_time =
        matches!(hour.len(), 1 | 2) && minute.len() == 2 && has_digits(hour) && has_digits(minute);
    is_time.then(|| Some((hour.parse().ok()?, minute.parse().ok()?)))?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn impossible_date(date: &str) -> TimestampProblem {
        TimestampProblem::ImpossibleDate {
            date: date.to_string(),
        }
    }

    fn impossible_time(time: &str) -> TimestampProblem {
        TimestampProblem::ImpossibleTime {
            time: time.to_string(),
        }
    }

    #[test]
    fn valid_timestamps_have_no_problem() {
        let lines = [
            "SCHEDULED: <2026-12-22 Tue 10:00-11:30 +1w -2d> [2026-12-22]",
            "CLOCK: [2026-03-02 Mon 09:05]--[2026-03-02 lun. 10:35] =>  1:30",
            "<2024-02-29 Thu> <2000-02-29 mardi> <2026-12-22 TUE 24:00>",
            // Day names of a language that is not known.
            "<2026-12-22 Di> <2026-12-22 火>",
        ];

        let problems = lines.map(timestamp_problems);

        assert_eq!(problems, [(); 4].map(|_| vec![]));
    }

    #[test]
    fn impossible_dates_and_times_are_found() {
        let line = "é <2026-02-30 Mon> [1900-02-29] <2026-13-01> <2026-01-00> \
                    <2026-12-22 Tue 25:10> <2026-12-22 9:00-9:75>";

        let expected = vec![
            impossible_date("2026-02-30"),
            impossible_date("1900-02-29"),
            impossible_date("2026-13-01"),
            impossible_date("2026-01-00"),
            impossible_time("25:10"),
            impossible_time("9:00-9:75"),
        ];
        assert_eq!(timestamp_problems(line), expected);
    }

    #[test]
    fn day_names_are_corrected_in_their_own_form() {
        let names = ["Mon", "mon", "Monday", "lun.", "lun", "Lundi", "mar."];
        let corrections = names.map(|name| corrected_day_name(name, 2));

        let expected = [
            Some("Tue"),
            Some("tue"),
            Some("Tuesday"),
            Some("mar."),
            Some("mar"),
            Some("Mardi"),
            None,
        ];
        assert_eq!(corrections, expected.map(|name| name.map(String::from)));
    }

    #[test]
    fn only_org_timestamps_are_read() {
        // Checked against Emacs: `org-element` finds no timestamp there.
        let line = "=<2026-02-30>= [[<2026-02-30>]] [[x][<2026-02-30>]] <2026-02-30Mon> \
                    <2026-2-30> 2026-02-30 <2026-02-30 Mon";
        assert_eq!(timestamp_problems(line), vec![]);
    }

    /// Two full cycles of the calendar, from a known day.
    #[test]
    fn weekdays_follow_each_other() {
        let dates = (1600..2400).flat_map(|year| {
            (1..=12).flat_map(move |month| {
                (1..=days_in_month(year, month))
                    .map(move |day| format!("{year:04}-{month:02}-{day:02}"))
            })
        });

        // January 1st, 1600 was a Saturday.
        let first_error = dates
            .enumerate()
            .find(|(day_count, date)| weekday(date) != Some((6 + day_count) % 7));

        assert_eq!(first_error, None);
        assert_eq!(weekday("2026-12-22"), Some(2));
        assert_eq!(weekday("0000-01-01"), Some(6));
    }
}
