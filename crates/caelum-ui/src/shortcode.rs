// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Writing emojis by name in the composer: spotting the ":name" being typed
//! and the ":name:" just finished, and finding the emojis they mean, among
//! them the conversation's custom ones.

use std::ops::Range;
use std::sync::LazyLock;

use caelum_core::{ImagePack, PackImage};
use emojis::Emoji;

/// The longest name typed after ":" that still counts as looking one up.
const LONGEST: usize = 64;
/// From how many characters on the emojis that fit are offered, so that a
/// smiley such as ":D" is none.
const SHORTEST: usize = 2;

/// The names of every emoji: its shortcodes, as on GitHub, and what Unicode
/// calls it, written like one.
static NAMES: LazyLock<Vec<(&'static Emoji, Vec<String>)>> = LazyLock::new(|| {
    emojis::iter()
        .map(|emoji| {
            let mut names: Vec<String> = emoji.shortcodes().map(str::to_owned).collect();
            let unicode = as_shortcode(emoji.name());
            if !names.contains(&unicode) {
                names.push(unicode);
            }
            (emoji, names)
        })
        .collect()
});

/// `name` in small letters, with "_" for whatever is between its words.
fn as_shortcode(name: &str) -> String {
    name.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join("_")
}

/// What a ":name" may mean.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Found<'a> {
    Emoji(&'static Emoji),
    Custom(&'a PackImage),
}

/// The ":name" being typed at `cursor` (a byte offset into `text`), unless
/// it is in code. Returns its byte range, ":" included, and what follows the
/// ":".
pub fn query_at(text: &str, cursor: usize) -> Option<(Range<usize>, String)> {
    let before = text.get(..cursor)?;
    let at = before.rfind(':')?;
    let query = &before[at + 1..];
    let fits = query.chars().all(in_name) && query.chars().count() <= LONGEST;
    (fits && opens(&before[..at]) && !in_code(before)).then(|| (at..cursor, query.to_owned()))
}

/// The ":name:" that ends at `cursor`, as [`query_at`] has it.
pub fn finished_at(text: &str, cursor: usize) -> Option<(Range<usize>, String)> {
    let before = text.get(..cursor)?.strip_suffix(':')?;
    let (range, name) = query_at(before, before.len())?;
    (!name.is_empty()).then_some((range.start..cursor, name))
}

fn in_name(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '-' | '+')
}

/// Whether a ":" after `before` can start a name: not within a word, an
/// address or a time, nor after another ":", unless that ends a custom
/// emoji's name.
fn opens(before: &str) -> bool {
    match before.chars().next_back() {
        Some(':') => finished_at(before, before.len()).is_some(),
        Some(c) => !in_name(c),
        None => true,
    }
}

/// Whether code marked with backticks is still open at the end of `before`.
fn in_code(before: &str) -> bool {
    before.matches('`').count() % 2 == 1
}

/// The custom emoji of `packs` written as `:name:`. The first pack to have
/// it wins, as when the message is sent.
pub fn custom<'a>(name: &str, packs: &'a [ImagePack]) -> Option<&'a PackImage> {
    emoticons(packs).find(|image| image.shortcode == name)
}

/// The emoji called `name`.
pub fn emoji(name: &str) -> Option<&'static Emoji> {
    let name = name.to_lowercase();
    emojis::get_by_shortcode(&name).or_else(|| {
        let mut all = NAMES.iter();
        all.find(|(_, names)| names.contains(&name))
            .map(|(emoji, _)| *emoji)
    })
}

fn emoticons(packs: &[ImagePack]) -> impl Iterator<Item = &PackImage> {
    let images = packs.iter().flat_map(|pack| &pack.images);
    images.filter(|image| image.emoticon)
}

/// How well `name` fits `query`, the best first: the same, beginning with
/// it, with a word that does, or with it anywhere.
fn fit(name: &str, query: &str) -> Option<u8> {
    let at = name.find(query)?;
    Some(match at {
        0 if name.len() == query.len() => 0,
        0 => 1,
        _ if name.contains(&format!("_{query}")) => 2,
        _ => 3,
    })
}

/// The emojis that a name starting or going on as `query` may mean, each
/// with the name that fits, the best first. Among those that fit alike,
/// custom ones come first and then those used lately (`recent`, the latest
/// first). Only those that `draws` says the device shows.
pub fn find<'a>(
    query: &str,
    packs: &'a [ImagePack],
    recent: &[String],
    draws: impl Fn(&'static Emoji) -> bool,
) -> Vec<(String, Found<'a>)> {
    if query.chars().count() < SHORTEST {
        return Vec::new();
    }
    let query = query.to_lowercase();
    let mut found: Vec<((u8, usize), String, Found)> = Vec::new();
    for image in emoticons(packs) {
        // Of two with the same name, only the first can be written.
        if let Some(fit) = fit(&image.shortcode.to_lowercase(), &query)
            && !found.iter().any(|(_, name, _)| *name == image.shortcode)
        {
            found.push(((fit, 0), image.shortcode.clone(), Found::Custom(image)));
        }
    }
    // Recent ones are kept in the skin tone they were picked in.
    let recent: Vec<_> = recent
        .iter()
        .filter_map(|emoji| emojis::get(emoji))
        .map(|emoji| {
            emoji
                .with_skin_tone(emojis::SkinTone::Default)
                .unwrap_or(emoji)
        })
        .collect();
    for (emoji, names) in NAMES.iter() {
        let best = names
            .iter()
            .filter_map(|name| Some((fit(name, &query)?, name)))
            .min_by_key(|(fit, _)| *fit);
        if let Some((fit, name)) = best
            && draws(emoji)
            // A custom emoji takes this name.
            && custom(name, packs).is_none()
        {
            let used = recent.iter().position(|r| r == emoji);
            let order = used.unwrap_or(recent.len()) + 1;
            found.push(((fit, order), name.clone(), Found::Emoji(emoji)));
        }
    }
    found.sort_by_key(|(order, ..)| *order);
    found
        .into_iter()
        .map(|(_, name, found)| (name, found))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pack(shortcodes: &[(&str, bool)]) -> ImagePack {
        ImagePack {
            id: "!a:example.org/pack".into(),
            name: "Pack".into(),
            avatar: None,
            own_avatar: false,
            usage: None,
            images: shortcodes
                .iter()
                .map(|(shortcode, emoticon)| PackImage {
                    shortcode: (*shortcode).to_owned(),
                    body: String::new(),
                    key: format!("mxc://example.org/{shortcode}"),
                    emoticon: *emoticon,
                    sticker: !emoticon,
                })
                .collect(),
            can_edit: false,
            everywhere: None,
        }
    }

    fn shown(found: &[(String, Found)]) -> Vec<String> {
        found
            .iter()
            .map(|(name, found)| match found {
                Found::Emoji(emoji) => format!("{emoji} {name}"),
                Found::Custom(_) => format!("custom {name}"),
            })
            .collect()
    }

    #[test]
    fn the_name_being_typed_after_a_colon_is_found() {
        let query = |text: &str| query_at(text, text.len());
        assert_eq!(query(":"), Some((0..1, String::new())));
        assert_eq!(query("hi :so"), Some((3..6, "so".into())));
        assert_eq!(query("hi (:+1"), Some((4..7, "+1".into())));
        assert_eq!(query("😭:so"), Some((4..7, "so".into())));
        assert_eq!(query_at("hi :so there", 6), Some((3..6, "so".into())));
        // After a custom emoji, which stays as its name.
        assert_eq!(query(":blob::ca"), Some((6..9, "ca".into())));
        // Finished, or never one.
        for text in [
            ":so ",
            ":)",
            "at 10:30",
            "https://example.org",
            "@ann:example",
            "std::vec",
            "a::b::vec",
            "::vec",
        ] {
            assert_eq!(query(text), None, "{text}");
        }
        assert_eq!(query("`x :so"), None);
        assert_eq!(query("```\nx\n:so"), None);
        assert_eq!(query("`x` :so"), Some((4..7, "so".into())));
    }

    #[test]
    fn a_name_between_colons_is_finished() {
        let finished = |text: &str| finished_at(text, text.len());
        assert_eq!(finished("hi :sob:"), Some((3..8, "sob".into())));
        assert_eq!(finished_at("hi :sob: x", 8), Some((3..8, "sob".into())));
        for text in ["::", ":sob", "10:30:", "main.rs:100:", "`:sob:", "std::io:"] {
            assert_eq!(finished(text), None, "{text}");
        }
    }

    #[test]
    fn names_mean_emojis() {
        let named = |name| emoji(name).map(Emoji::as_str);
        assert_eq!(named("sob"), Some("😭"));
        assert_eq!(named("SOB"), Some("😭"));
        assert_eq!(named("+1"), Some("👍"));
        assert_eq!(named("thumbsup"), Some("👍"));
        assert_eq!(named("loudly_crying_face"), Some("😭"));
        assert_eq!(named("no_such_emoji"), None);
        assert_eq!(named(""), None);
        // Each can be written, by a name that can be typed.
        for (emoji, names) in NAMES.iter() {
            assert!(
                names
                    .iter()
                    .any(|n| !n.is_empty() && n.chars().all(in_name)),
                "{emoji}: {names:?}"
            );
        }
    }

    #[test]
    fn the_best_fit_comes_first() {
        let find = |query, recent: &[String]| shown(&find(query, &[], recent, |_| true));
        assert_eq!(find("sob", &[])[0], "😭 sob");
        assert_eq!(find("heart", &[])[0], "❤️ heart");
        assert!(find("s", &[]).is_empty(), "too short to tell");
        assert!(find("nosuchemoji", &[]).is_empty());
        // The name shown is the one being typed.
        assert_eq!(find("thumbsu", &[]), ["👍 thumbsup"]);

        assert_ne!(find("smi", &[])[0], "😼 smirk_cat");
        assert_eq!(find("smi", &["😼".into()])[0], "😼 smirk_cat");
        // Whatever its tone was. The same name still comes before it.
        assert_eq!(find("wav", &["👋🏿".into()])[0], "👋 wave");
        assert_eq!(find("joy", &["😹".into()])[..2], ["😂 joy", "😹 joy_cat"]);
    }

    #[test]
    fn what_the_device_cannot_draw_is_not_offered() {
        let found = find("sob", &[], &[], |emoji| emoji.as_str() != "😭");
        assert!(!shown(&found).iter().any(|name| name.contains("😭")));
    }

    #[test]
    fn custom_emoji_are_offered_and_win_their_name() {
        let packs = [
            pack(&[("sob", true), ("Blobcat", true), ("jamcat", false)]),
            pack(&[("sob", true)]),
        ];
        let find = |query| shown(&find(query, &packs, &[], |_| true));
        let sob = find("sob");
        assert_eq!(sob[0], "custom sob");
        assert!(!sob[1..].contains(&"custom sob".to_owned()));
        assert!(!sob.contains(&"😭 sob".to_owned()));
        assert_eq!(find("blobc"), ["custom Blobcat"]);
        assert!(find("jamcat").is_empty(), "a sticker is not written");
        assert_eq!(custom("sob", &packs).unwrap().key, "mxc://example.org/sob");
        assert!(custom("blobcat", &packs).is_none());
    }
}
