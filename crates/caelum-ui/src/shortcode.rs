// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Emoji written as `:shortcode:` in the composer, as in Discord: the
//! `:name` being typed, which the composer offers emoji and stickers for,
//! and a finished `:name:` for an emoji of Unicode's, which becomes the
//! emoji itself. A custom emoji keeps its `:name:`, for the backend to
//! send as its picture.

use std::ops::Range;

/// The longest name typed after ":" that still counts as looking an emoji up.
const LONGEST: usize = 48;

/// Whether `c` can be in a shortcode, as Discord writes them and as the
/// packs name their pictures.
pub fn in_shortcode(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '+')
}

/// Whether a ":" at the end of `before` starts a shortcode rather than
/// belonging to a time, an address or the like: not after a letter or a
/// digit, and after the closing ":" of a shortcode just before it, as in
/// ":sob::wave:".
fn starts(before: &str) -> bool {
    match before.chars().next_back() {
        None => true,
        Some(':') => {
            let inner = &before[..before.len() - 1];
            match inner.rfind(':') {
                Some(colon) => {
                    let name = &inner[colon + 1..];
                    !name.is_empty()
                        && name.chars().count() <= LONGEST
                        && name.chars().all(in_shortcode)
                        && starts(&inner[..colon])
                }
                None => false,
            }
        }
        Some(c) => !c.is_alphanumeric(),
    }
}

/// The ":name" being typed at `cursor` (a byte offset into `text`): a ":"
/// at the start or after whitespace, then a name with no whitespace up to
/// the cursor. Returns its byte range, ":" included, and the name so far.
/// A finished ":name:" is not one: the closing ":" ends it.
pub fn query_at(text: &str, cursor: usize) -> Option<(Range<usize>, String)> {
    let before = text.get(..cursor)?;
    let colon = before.rfind(':')?;
    let query = &before[colon + 1..];
    if query.is_empty()
        || query.chars().count() > LONGEST
        || !query.chars().all(in_shortcode)
        || !starts(&before[..colon])
    {
        return None;
    }
    Some((colon..cursor, query.to_owned()))
}

/// The finished ":name:" ending at `cursor`, if there is one: its byte
/// range and its name.
pub fn finished_at(text: &str, cursor: usize) -> Option<(Range<usize>, String)> {
    let before = text.get(..cursor)?;
    let inner = before.strip_suffix(':')?;
    let colon = inner.rfind(':')?;
    let name = &inner[colon + 1..];
    if name.is_empty()
        || name.chars().count() > LONGEST
        || !name.chars().all(in_shortcode)
        || !starts(&inner[..colon])
    {
        return None;
    }
    Some((colon..cursor, name.to_owned()))
}

/// The emoji of Unicode's that `name` is a shortcode for, such as 😭 for
/// "sob".
pub fn unicode(name: &str) -> Option<&'static str> {
    emojis::get_by_shortcode(&name.to_lowercase()).map(|emoji| emoji.as_str())
}

/// `text` with every finished ":name:" for an emoji of Unicode's turned
/// into the emoji, but for the names in `custom`, which are custom emoji
/// and keep their shortcode. What is in code, between backticks, is left
/// as it is.
pub fn expand(text: &str, custom: &[String]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    let mut code = false;
    while let Some(at) = rest.find([':', '`']) {
        let (head, tail) = rest.split_at(at);
        out.push_str(head);
        if let Some(after) = tail.strip_prefix('`') {
            code = !code;
            out.push('`');
            rest = after;
            continue;
        }
        // By what came before it in the text as written, so that
        // ":sob::wave:" turns into both emoji.
        let before = &text[..text.len() - tail.len()];
        let finished = (!code && starts(before))
            .then(|| {
                let inner = &tail[1..];
                let end = inner.find(':')?;
                let name = &inner[..end];
                let after = &inner[end + 1..];
                let ends = after
                    .chars()
                    .next()
                    .is_none_or(|c| c.is_whitespace() || c.is_ascii_punctuation());
                (ends
                    && !name.is_empty()
                    && name.chars().count() <= LONGEST
                    && name.chars().all(in_shortcode)
                    && !custom.iter().any(|c| c.eq_ignore_ascii_case(name)))
                .then(|| (name.to_owned(), end + 2))
            })
            .flatten()
            .and_then(|(name, len)| unicode(&name).map(|emoji| (emoji, len)));
        match finished {
            Some((emoji, len)) => {
                out.push_str(emoji);
                rest = &tail[len..];
            }
            None => {
                out.push(':');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_being_typed_after_a_colon_is_found() {
        assert_eq!(query_at(":so", 3), Some((0..3, "so".into())));
        assert_eq!(query_at("hi :so", 6), Some((3..6, "so".into())));
        assert_eq!(query_at("hi :so there", 6), Some((3..6, "so".into())));
        assert_eq!(query_at("(:+1", 4), Some((1..4, "+1".into())));
        // No name yet, a space in it, or a finished shortcode.
        assert_eq!(query_at("hi :", 4), None);
        assert_eq!(query_at(":so sad", 7), None);
        assert_eq!(query_at(":sob:", 5), None);
        // A time and an address are not shortcodes being typed.
        assert_eq!(query_at("at 12:30", 8), None);
        assert_eq!(query_at("see https://x", 13), None);
        // A cursor inside a character is no position at all.
        assert_eq!(query_at(":ë", 2), None);
    }

    #[test]
    fn a_finished_shortcode_is_found_where_it_ends() {
        assert_eq!(finished_at(":sob:", 5), Some((0..5, "sob".into())));
        assert_eq!(finished_at("hi :sob:!", 8), Some((3..8, "sob".into())));
        assert_eq!(finished_at(":sob", 4), None);
        assert_eq!(finished_at("12:30:", 6), None);
        assert_eq!(finished_at("::", 2), None);
    }

    #[test]
    fn unicode_shortcodes_become_their_emoji() {
        assert_eq!(unicode("sob"), Some("😭"));
        assert_eq!(unicode("SOB"), Some("😭"));
        assert_eq!(unicode("no_such_emoji"), None);
        let custom = vec!["sob".to_owned()];
        assert_eq!(expand("hi :sob: :wave:", &[]), "hi 😭 👋");
        assert_eq!(expand(":sob::wave:", &[]), "😭👋");
        assert_eq!(query_at(":sob::wa", 8), Some((5..8, "wa".into())));
        // A custom emoji of that name keeps its shortcode, and code is code.
        assert_eq!(expand("hi :sob: :wave:", &custom), "hi :sob: 👋");
        assert_eq!(expand("`:sob:` and :sob:", &[]), "`:sob:` and 😭");
        assert_eq!(expand("at 12:30, :unknown:", &[]), "at 12:30, :unknown:");
    }
}
