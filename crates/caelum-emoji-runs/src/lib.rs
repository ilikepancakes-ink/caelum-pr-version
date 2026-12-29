// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Which parts of a text the emoji font draws. The patched text systems of
//! GPUI for macOS and Windows ask this (`patches/gpui_platform_apple` and
//! `patches/gpui_platform_windows`): left to themselves, Core Text and
//! DirectWrite take the system's emojis. On the other platforms
//! `patches/gpui_renderer_wgpu` decides it, by the same rules.

use std::ops::Range;

use unicode_properties::{EmojiStatus, UnicodeEmoji as _};
use unicode_segmentation::UnicodeSegmentation as _;

/// Asks for text (U+FE0E) or an emoji (U+FE0F).
const TEXT: char = '\u{fe0e}';
const EMOJI: char = '\u{fe0f}';
/// Joins emojis into one.
const JOINER: char = '\u{200d}';
/// Makes a keycap of the character before.
const KEYCAP: char = '\u{20e3}';

/// The byte ranges of `text` to draw with the emoji font: emojis that it has
/// all of, and characters that can be one and that the text's own font lacks.
/// Neighbors are one range.
pub fn emoji_runs(
    text: &str,
    text_font_has: impl Fn(char) -> bool,
    emoji_font_has: impl Fn(char) -> bool,
) -> Vec<Range<usize>> {
    let mut runs: Vec<Range<usize>> = Vec::new();
    // Most text is.
    if text.is_ascii() {
        return runs;
    }
    for (start, grapheme) in text.grapheme_indices(true) {
        if !(is_emoji(grapheme) || is_lacking_emoji(grapheme, &text_font_has)) {
            continue;
        }
        let drawn = |c| matches!(c, EMOJI | JOINER) || emoji_font_has(c);
        if !grapheme.chars().all(drawn) {
            continue;
        }
        let end = start + grapheme.len();
        match runs.last_mut() {
            Some(last) if last.end == start => last.end = end,
            _ => runs.push(start..end),
        }
    }
    runs
}

/// Whether `grapheme` is shown as an emoji rather than as text (UTS #51).
fn is_emoji(grapheme: &str) -> bool {
    !grapheme.contains(TEXT)
        && grapheme.chars().any(|c| {
            matches!(c, EMOJI | KEYCAP)
                || matches!(
                    c.emoji_status(),
                    EmojiStatus::EmojiPresentation
                        | EmojiStatus::EmojiPresentationAndModifierBase
                        | EmojiStatus::EmojiPresentationAndEmojiComponent
                        | EmojiStatus::EmojiPresentationAndModifierAndEmojiComponent
                )
        })
}

/// Whether `grapheme` is text that can be an emoji, and that the text's font
/// does not have.
fn is_lacking_emoji(grapheme: &str, text_font_has: impl Fn(char) -> bool) -> bool {
    let first = grapheme.chars().next();
    !grapheme.contains(TEXT)
        && first.is_some_and(|c| !c.is_ascii() && c.is_emoji_char() && !text_font_has(c))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What is drawn as emojis, where the text's font has ASCII, "é" and "❤",
    /// and the emoji font all but "🫫".
    fn emojis(text: &str) -> Vec<&str> {
        let text_font_has = |c: char| c.is_ascii() || matches!(c, 'é' | '❤');
        let runs = emoji_runs(text, text_font_has, |c| c != '🫫');
        runs.into_iter().map(|run| &text[run]).collect()
    }

    #[test]
    fn text_is_left_alone() {
        for text in ["", "Hello, 123 #1!", "é", "日本語", "\u{fe0e}"] {
            assert!(emojis(text).is_empty(), "{text}");
        }
    }

    #[test]
    fn emojis_are_whole_and_neighbors_together() {
        assert_eq!(emojis("Hi 😀👩‍🚀 é 👍🏽!"), ["😀👩‍🚀", "👍🏽"]);
        assert_eq!(emojis("🇫🇷 1️⃣ 🏴‍☠️"), ["🇫🇷", "1️⃣", "🏴‍☠️"]);
    }

    #[test]
    fn what_can_be_both_is_what_was_asked_for() {
        assert_eq!(emojis("❤ ❤️ ❤\u{fe0e}"), ["❤️"]);
        // The text's font lacks this one.
        assert_eq!(emojis("☀ ☀️ ☀\u{fe0e}"), ["☀", "☀️"]);
    }

    #[test]
    fn what_the_emoji_font_lacks_is_left_to_others() {
        assert_eq!(emojis("🫫😀"), ["😀"]);
        assert!(emojis("😀\u{200d}🫫").is_empty());
    }
}
