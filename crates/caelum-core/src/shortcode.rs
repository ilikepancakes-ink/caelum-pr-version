// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Emoji written as `:shortcode:` in a text: what can be one, and where in
//! the text they stand. Those in code and in links are only text.

use std::ops::Range;

/// The longest name between the colons, in characters.
pub const LONGEST: usize = 48;

/// Whether `c` can be in a shortcode: a letter or digit of any script, or
/// one of the signs that Unicode's have.
pub fn is_part(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '-' | '+')
}

/// Whether `name` can stand between the colons.
pub fn is_name(name: &str) -> bool {
    !name.is_empty() && name.chars().count() <= LONGEST && name.chars().all(is_part)
}

/// The `:name:`s in `text` that `known` knows, each with what it made of its
/// range and its name, in order and apart from each other. A colon that
/// closes a name nobody knows may open the next.
pub fn finished<T>(
    text: &str,
    mut known: impl FnMut(&Range<usize>, &str) -> Option<T>,
) -> Vec<(Range<usize>, T)> {
    let mut found = Vec::new();
    if text.matches(':').count() < 2 {
        return found;
    }
    let mut verbatim = code(text).0;
    verbatim.extend(crate::links::all_links(text));
    let mut at = 0;
    while let Some(open) = text[at..].find(':').map(|i| at + i) {
        let Some(close) = text[open + 1..].find(':').map(|i| open + 1 + i) else {
            break;
        };
        let range = open..close + 1;
        if let Some(over) = verbatim
            .iter()
            .find(|v| v.start < range.end && range.start < v.end)
        {
            // Past this colon, or past all that is verbatim if it is in it.
            at = if over.contains(&open) {
                over.end
            } else {
                open + 1
            };
            continue;
        }
        let name = &text[open + 1..close];
        let made = is_name(name).then(|| known(&range, name)).flatten();
        at = match made {
            Some(made) => {
                found.push((range, made));
                close + 1
            }
            None => close,
        };
    }
    found
}

/// Whether what is typed after `before` is in code: in a block that is not
/// closed yet, or after a backtick of the same line that is not.
pub fn in_code(before: &str) -> bool {
    code(before).1
}

/// Where the code in `text` is, with its backticks, and whether `text` ends
/// in code that is still open. A lone backtick is no code.
fn code(text: &str) -> (Vec<Range<usize>>, bool) {
    let mut found = Vec::new();
    let mut block = None;
    let mut open = false;
    let mut at = 0;
    for line in text.split('\n') {
        let end = at + line.len();
        let fence = line
            .trim_start()
            .strip_prefix("```")
            .is_some_and(|rest| !rest.trim_start_matches('`').contains('`'));
        open = false;
        match (block, fence) {
            (Some(start), true) => {
                found.push(start..end);
                block = None;
            }
            (Some(_), false) => {}
            (None, true) => block = Some(at),
            (None, false) => open = code_in_line(line, at, &mut found),
        }
        at = end + 1;
    }
    if let Some(start) = block {
        found.push(start..text.len());
        open = true;
    }
    (found, open)
}

/// Adds the code among the words of a line that starts at `base`: from some
/// backticks to as many more. Returns whether some are not closed.
fn code_in_line(line: &str, base: usize, found: &mut Vec<Range<usize>>) -> bool {
    let ticks = |from: usize| {
        let start = from + line[from..].find('`')?;
        let count = line[start..].bytes().take_while(|&b| b == b'`').count();
        Some(start..start + count)
    };
    let mut open = false;
    let mut at = 0;
    while let Some(first) = ticks(at) {
        let mut from = first.end;
        let close = std::iter::from_fn(|| {
            let next = ticks(from)?;
            from = next.end;
            Some(next)
        })
        .find(|next| next.len() == first.len());
        at = match close {
            Some(close) => {
                found.push(base + first.start..base + close.end);
                close.end
            }
            None => {
                open = true;
                first.end
            }
        };
    }
    open
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The names found in `text`, all of them known but "no".
    fn names(text: &str) -> Vec<String> {
        finished(text, |range, name| {
            assert_eq!(text[range.clone()], format!(":{name}:"));
            (name != "no").then(|| name.to_owned())
        })
        .into_iter()
        .map(|(_, name)| name)
        .collect()
    }

    #[test]
    fn names_are_found_whatever_is_beside_them() {
        assert_eq!(names(":cat:"), ["cat"]);
        assert_eq!(names("hi:cat:😀:tea::кот:。"), ["cat", "tea", "кот"]);
        // The colon that closes an unknown one opens the next.
        assert_eq!(names(":no:cat:"), ["cat"]);
        assert_eq!(names(":no way: :cat:"), ["cat"]);
        assert!(names("no: colons :here").is_empty());
        assert!(names(&format!(":{}:", "x".repeat(LONGEST + 1))).is_empty());
    }

    #[test]
    fn code_and_links_are_only_text() {
        assert_eq!(names("`:cat:` :tea:"), ["tea"]);
        assert_eq!(names("``a ` :cat:`` :tea:"), ["tea"]);
        assert_eq!(names("```\n:cat:\n```\n:tea:"), ["tea"]);
        assert!(names("```\n:cat:").is_empty());
        assert_eq!(names("https://example.org/:cat:/a :tea:"), ["tea"]);
        // A lone backtick starts none.
        assert_eq!(names("it`s :cat:"), ["cat"]);
    }

    #[test]
    fn code_being_typed_is_open() {
        assert!(in_code("a `b"));
        assert!(in_code("```\nlet"));
        assert!(!in_code("a `b` c"));
        assert!(!in_code("```\nlet\n```\n"));
        assert!(!in_code("it`s\nnext"));
    }
}
