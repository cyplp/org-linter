//! What a heading line holds besides its title: TODO keyword, priority, tags
//! and statistics cookies.

use crate::line_kind::LineKind;

const DEFAULT_TODO_KEYWORDS: [&str; 2] = ["TODO", "DONE"];

/// Keywords of the file that set its TODO keywords.
const TODO_SETTINGS: [&str; 3] = ["TODO", "SEQ_TODO", "TYP_TODO"];

const COMMENT_KEYWORD: &str = "COMMENT";

/// TODO keywords of a file. Those set in the configuration of Emacs cannot be
/// known.
pub struct TodoKeywords(Vec<String>);

impl TodoKeywords {
    /// The keywords that the file sets, or those of Org.
    pub fn of_lines(lines: &[String], kinds: &[LineKind]) -> Self {
        let keywords: Vec<String> = lines
            .iter()
            .zip(kinds)
            .filter(|(_, kind)| **kind == LineKind::Directive)
            .filter_map(|(line, _)| todo_setting(line))
            .flat_map(str::split_whitespace)
            .filter(|word| *word != "|")
            // `WAIT(w@/!)`: the parenthesis holds a key and logging options.
            .map(|word| word.split('(').next().unwrap_or(word).to_string())
            .collect();

        if keywords.is_empty() {
            Self(DEFAULT_TODO_KEYWORDS.map(String::from).to_vec())
        } else {
            Self(keywords)
        }
    }

    fn contains(&self, word: &str) -> bool {
        self.0.iter().any(|keyword| keyword == word)
    }
}

/// Value of a `#+TODO:` line.
fn todo_setting(line: &str) -> Option<&str> {
    let (name, value) = line.trim_start().strip_prefix("#+")?.split_once(':')?;
    TODO_SETTINGS
        .iter()
        .any(|setting| name.eq_ignore_ascii_case(setting))
        .then_some(value)
}

/// Title of a heading line, without its stars, TODO keyword, priority, tags
/// and statistics cookies, blanks being reduced to one space.
///
/// ```
/// use org_linter::heading::{heading_title, TodoKeywords};
///
/// let keywords = TodoKeywords::of_lines(&[], &[]);
/// let line = "** TODO [#A] Buy  bread [1/3] :home:";
///
/// assert_eq!(heading_title(line, &keywords), "Buy bread");
/// ```
pub fn heading_title(line: &str, keywords: &TodoKeywords) -> String {
    let mut rest = line.trim_start_matches('*').trim();

    if let Some(after_keyword) = strip_first_word(rest, |word| keywords.contains(word)) {
        rest = after_keyword;
    }
    if let Some(after_priority) = strip_first_word(rest, is_priority) {
        rest = after_priority;
    }
    // Alone, it is the title.
    let after_comment = strip_first_word(rest, |word| word == COMMENT_KEYWORD);
    if let Some(after_comment) = after_comment.filter(|title| !title.is_empty()) {
        rest = after_comment;
    }

    without_cookies(without_tags(rest))
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// What follows the first word of `text`, if it `is_expected`.
fn strip_first_word(text: &str, is_expected: impl Fn(&str) -> bool) -> Option<&str> {
    let word_end = text.find([' ', '\t']).unwrap_or(text.len());
    let (word, rest) = text.split_at(word_end);
    is_expected(word).then(|| rest.trim_start())
}

/// `[#A]`: a single character. Org reads `[#12]` as part of the title.
fn is_priority(word: &str) -> bool {
    word.strip_prefix("[#")
        .and_then(|rest| rest.strip_suffix(']'))
        .is_some_and(|value| value.chars().count() == 1)
}

fn without_tags(title: &str) -> &str {
    let last_word_start = title.rfind([' ', '\t']).map_or(0, |idx| idx + 1);
    let last_word = &title[last_word_start..];
    let has_tags = last_word.len() > 2
        && last_word.starts_with(':')
        && last_word.ends_with(':')
        && last_word
            .chars()
            .all(|ch| ch.is_alphanumeric() || "_@#%:".contains(ch));
    if has_tags {
        title[..last_word_start].trim_end()
    } else {
        title
    }
}

fn without_cookies(title: &str) -> String {
    let mut kept = String::with_capacity(title.len());
    let mut rest = title;

    while let Some(start) = rest.find('[') {
        kept.push_str(&rest[..start]);
        rest = &rest[start..];
        let cookie_length = cookie_length(rest);
        if cookie_length == 0 {
            kept.push('[');
            rest = &rest[1..];
        } else {
            rest = &rest[cookie_length..];
        }
    }

    kept + rest
}

/// Length of the statistics cookie starting `text`, `[1/3]` or `[33%]`, with
/// or without its numbers. Zero if there is none.
fn cookie_length(text: &str) -> usize {
    let Some(end) = text.find(']') else { return 0 };
    let content = &text[1..end];
    let has_digits = |number: &str| number.bytes().all(|byte| byte.is_ascii_digit());
    let is_cookie = content.strip_suffix('%').is_some_and(has_digits)
        || content
            .split_once('/')
            .is_some_and(|(done, total)| has_digits(done) && has_digits(total));
    if is_cookie {
        end + 1
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Document;

    fn titles(content: &str) -> Vec<String> {
        let document = Document::from_content(content);
        let kinds = document.line_kinds();
        let keywords = TodoKeywords::of_lines(&document.lines, &kinds);
        document
            .lines
            .iter()
            .zip(&kinds)
            .filter(|(_, kind)| kind.heading_level().is_some())
            .map(|(line, _)| heading_title(line, &keywords))
            .collect()
    }

    #[test]
    fn titles_are_read_like_org_does() {
        // Checked against Emacs: `org-link-search`.
        let content = concat!(
            "* DONE [#A] COMMENT Title\n",
            "* [#A] TODO Title\n",
            "* NEXT  Title [2/3] end [50%] [/] :a:b_c:\n",
            "* [[https://a.org][x]] [a/b]\n",
            "* TODO\n",
            "* TODOS Title :not a tag:\n",
            "* COMMENT\n* [#12] Title\n",
        );

        let expected = [
            "Title",
            "TODO Title",
            "NEXT Title end",
            "[[https://a.org][x]] [a/b]",
            "",
            "TODOS Title :not a tag:",
            "COMMENT",
            "[#12] Title",
        ];
        assert_eq!(titles(content), expected);
    }

    #[test]
    fn todo_keywords_of_the_file_replace_the_default_ones() {
        let content = concat!(
            "#+TODO: NEXT(n) | FAIT(f@/!)\n",
            "#+seq_todo: WAIT\n",
            "* NEXT a\n* FAIT b\n* WAIT c\n* TODO d\n",
        );
        assert_eq!(titles(content), ["a", "b", "c", "TODO d"]);
    }
}
