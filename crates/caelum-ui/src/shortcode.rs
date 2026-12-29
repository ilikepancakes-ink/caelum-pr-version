// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Emoji written as `:shortcode:` in the composer, as in Discord: the
//! `:name` being typed, which the composer offers emoji and stickers for,
//! and a finished `:name:` for an emoji of Unicode's, which becomes the
//! emoji itself. A custom emoji keeps its `:name:`, for the backend to
//! send as its picture.

use std::ops::Range;

use caelum_core::shortcode::{finished, in_code, is_name};

/// Whether a ":" at the end of `before` starts a shortcode rather than
/// belonging to a time, an address or the like: not after a letter or a
/// digit, and after the closing ":" of a shortcode just before it, as in
/// ":sob::wave:".
fn starts(before: &str) -> bool {
    match before.chars().next_back() {
        None => true,
        Some(':') => {
            let inner = &before[..before.len() - 1];
            inner
                .rfind(':')
                .is_some_and(|colon| is_name(&inner[colon + 1..]) && starts(&inner[..colon]))
        }
        Some(c) => !c.is_alphanumeric(),
    }
}

/// Whether `query` is enough to offer emoji for. Enter picks one of them, so
/// ":D", ":3" and ":-P" have to stay what was typed; a single character of
/// another script can be a word.
fn is_enough(query: &str) -> bool {
    let mut chars = query.chars();
    match chars.next() {
        Some('+' | '-') => chars.next() == Some('1'),
        Some(first) => !first.is_ascii() || chars.next().is_some(),
        None => false,
    }
}

/// The ":name" being typed at `cursor` (a byte offset into `text`), outside
/// of code: a ":" that starts one, then a name up to the cursor. Returns its
/// byte range, ":" included, and the name so far. A finished ":name:" is not
/// one: the closing ":" ends it.
pub fn query_at(text: &str, cursor: usize) -> Option<(Range<usize>, String)> {
    let before = text.get(..cursor)?;
    let colon = before.rfind(':')?;
    let query = &before[colon + 1..];
    let offers = is_name(query)
        && is_enough(query)
        && starts(&before[..colon])
        && !in_code(&before[..colon]);
    offers.then(|| (colon..cursor, query.to_owned()))
}

/// The finished ":name:" ending at `cursor`, outside of code, if there is
/// one: its byte range and its name.
pub fn finished_at(text: &str, cursor: usize) -> Option<(Range<usize>, String)> {
    let before = text.get(..cursor)?;
    let inner = before.strip_suffix(':')?;
    let colon = inner.rfind(':')?;
    let name = &inner[colon + 1..];
    let ends = is_name(name) && starts(&inner[..colon]) && !in_code(&inner[..colon]);
    ends.then(|| (colon..cursor, name.to_owned()))
}

/// The emoji of Unicode's that `name` is a shortcode for, such as 😭 for
/// "sob".
pub fn unicode(name: &str) -> Option<&'static str> {
    emojis::get_by_shortcode(&name.to_lowercase()).map(|emoji| emoji.as_str())
}

/// Whether one of `custom`, the names of custom emoji, is `name`.
pub fn is_custom(name: &str, custom: &[String]) -> bool {
    let name = name.to_lowercase();
    custom.iter().any(|custom| custom.to_lowercase() == name)
}

/// `text` with every finished ":name:" for an emoji of Unicode's turned
/// into the emoji, but for the names in `custom`, which are custom emoji
/// and keep their shortcode. Code and links are left as they are.
pub fn expand(text: &str, custom: &[String]) -> String {
    let found = finished(text, |range, name| {
        let apart =
            starts(&text[..range.start]) && !text[range.end..].starts_with(char::is_alphanumeric);
        (apart && !is_custom(name, custom))
            .then(|| unicode(name))
            .flatten()
    });
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for (range, emoji) in found {
        out.push_str(&text[at..range.start]);
        out.push_str(emoji);
        at = range.end;
    }
    out.push_str(&text[at..]);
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
        assert_eq!(query_at(":ко", 5), Some((0..5, "ко".into())));
        // Nor is what is in code.
        assert_eq!(query_at("`:so", 4), None);
        assert_eq!(query_at("`a` :so", 7), Some((4..7, "so".into())));
    }

    #[test]
    fn enter_after_a_smiley_offers_nothing_to_pick() {
        for smiley in [":D", ":P", ":o", ":3", ":x", ":-D", ":-P", ":-3", ":+"] {
            assert_eq!(query_at(smiley, smiley.len()), None, "{smiley}");
        }
        assert_eq!(query_at(":-1", 3), Some((0..3, "-1".into())));
        assert_eq!(query_at(":猫", 4), Some((0..4, "猫".into())));
    }

    #[test]
    fn a_finished_shortcode_is_found_where_it_ends() {
        assert_eq!(finished_at(":sob:", 5), Some((0..5, "sob".into())));
        assert_eq!(finished_at("hi :sob:!", 8), Some((3..8, "sob".into())));
        assert_eq!(finished_at(":sob", 4), None);
        assert_eq!(finished_at("12:30:", 6), None);
        assert_eq!(finished_at("::", 2), None);
        assert_eq!(finished_at("use `:sob:", 10), None);
        assert_eq!(finished_at("```\n:sob:", 9), None);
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
        assert_eq!(expand("👋:sob:👋。:wave:。", &[]), "👋😭👋。👋。");
        assert_eq!(expand(":cat::sob:", &["cat".to_owned()]), ":cat:😭");
        let link = "https://example.org/:sob:/a";
        assert_eq!(expand(link, &[]), link);
    }
}
