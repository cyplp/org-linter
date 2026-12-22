//! What a heading line holds besides its title: TODO keyword, priority, tags
//! and statistics cookies.

use crate::line_kind::LineKind;

const DEFAULT_TODO_SEQUENCE: &str = "TODO | DONE";

/// Keywords of the file that set its TODO keywords.
const TODO_SETTINGS: [&str; 3] = ["TODO", "SEQ_TODO", "TYP_TODO"];

const COMMENT_KEYWORD: &str = "COMMENT";

/// TODO keywords of a file. Those set in the configuration of Emacs cannot be
/// known.
pub struct TodoKeywords {
    todo: Vec<String>,
    done: Vec<String>,
    is_set_by_file: bool,
}

/// What a heading is to those who count tasks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeadingState {
    Todo,
    Done,
    /// Its first word may be a keyword set in the configuration of Emacs.
    MaybeTask,
    Plain,
}

impl TodoKeywords {
    /// The keywords that the file sets, or those of Org.
    pub fn of_lines(lines: &[String], kinds: &[LineKind]) -> Self {
        let mut keywords = Self {
            todo: vec![],
            done: vec![],
            is_set_by_file: true,
        };
        let settings = lines
            .iter()
            .zip(kinds)
            .filter(|(_, kind)| **kind == LineKind::Directive)
            .filter_map(|(line, _)| todo_setting(line));
        for setting in settings {
            keywords.read_sequence(setting);
        }

        if keywords.todo.is_empty() && keywords.done.is_empty() {
            keywords.read_sequence(DEFAULT_TODO_SEQUENCE);
            keywords.is_set_by_file = false;
        }
        keywords
    }

    /// `TODO NEXT(n) | DONE(d@/!)`: the parenthesis holds a key and logging
    /// options. Without a bar, only the last keyword means that it is done.
    fn read_sequence(&mut self, sequence: &str) {
        let (todo, done) = match sequence.split_once('|') {
            Some(parts) => parts,
            None => {
                let trimmed = sequence.trim();
                let last_word_start = trimmed.rfind([' ', '\t']).map_or(0, |idx| idx + 1);
                trimmed.split_at(last_word_start)
            }
        };
        let names = |words: &str| -> Vec<String> {
            words
                .split_whitespace()
                .map(|word| word.split('(').next().unwrap_or(word).to_string())
                .collect()
        };
        self.todo.extend(names(todo));
        self.done.extend(names(done));
    }

    fn contains(&self, word: &str) -> bool {
        self.todo
            .iter()
            .chain(&self.done)
            .any(|keyword| keyword == word)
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

/// State of the task that a heading line may be.
pub(crate) fn heading_state(line: &str, keywords: &TodoKeywords) -> HeadingState {
    let content = line.trim_start_matches('*').trim();
    let (first_word, rest) = content.split_once([' ', '\t']).unwrap_or((content, ""));

    if keywords.done.iter().any(|keyword| keyword == first_word) {
        HeadingState::Done
    } else if keywords.contains(first_word) {
        HeadingState::Todo
    } else if !keywords.is_set_by_file && !rest.is_empty() && can_be_todo_keyword(first_word) {
        HeadingState::MaybeTask
    } else {
        HeadingState::Plain
    }
}

/// Whether a word looks like a TODO keyword, as `NEXT` does.
pub(crate) fn can_be_todo_keyword(word: &str) -> bool {
    word.chars().count() > 1
        && word != COMMENT_KEYWORD
        && word
            .chars()
            .all(|ch| ch.is_uppercase() || matches!(ch, '-' | '_'))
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
    let mut rest = after_keyword_and_priority(line, keywords);
    // Alone, it is the title for the links.
    let after_comment = strip_first_word(rest, |word| word == COMMENT_KEYWORD);
    if let Some(after_comment) = after_comment.filter(|title| !title.is_empty()) {
        rest = after_comment;
    }

    without_cookies(without_tags(rest))
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Whether a heading line has a title, besides what may be around it: TODO
/// keyword, priority, `COMMENT`, tags and statistics cookies.
///
/// ```
/// use org_linter::heading::{has_title, TodoKeywords};
///
/// let keywords = TodoKeywords::of_lines(&[], &[]);
/// let answers = ["* TODO Buy bread", "* TODO [#A] :home:"].map(|line| has_title(line, &keywords));
///
/// assert_eq!(answers, [true, false]);
/// ```
pub fn has_title(line: &str, keywords: &TodoKeywords) -> bool {
    let rest = after_keyword_and_priority(line, keywords);
    let title = strip_first_word(rest, |word| word == COMMENT_KEYWORD).unwrap_or(rest);
    !without_cookies(without_tags(title)).trim().is_empty()
}

fn after_keyword_and_priority<'line>(line: &'line str, keywords: &TodoKeywords) -> &'line str {
    let content = line.trim_start_matches('*').trim();
    let after_keyword =
        strip_first_word(content, |word| keywords.contains(word)).unwrap_or(content);
    strip_first_word(after_keyword, is_priority).unwrap_or(after_keyword)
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
pub(crate) fn cookie_length(text: &str) -> usize {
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
