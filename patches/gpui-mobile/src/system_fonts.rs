//! Which of Android's Noto fonts to load for the scripts and symbols that the
//! UI fonts lack.
//!
//! The names differ between Android versions and phones: Devanagari is in
//! `NotoSansDevanagari-Regular.otf` or `NotoSansDevanagari-VF.ttf`, Arabic in
//! `NotoNaskhArabic-Regular.ttf`. So the fonts are picked from what
//! `/system/fonts` holds, not from a fixed list.

/// Styles other than the regular one: one font a script is enough to fall
/// back to.
const OTHER_STYLES: [&str; 7] = [
    "Bold",
    "Italic",
    "Medium",
    "Light",
    "Thin",
    "Black",
    "Condensed",
];

/// Picks the fonts to fall back to from `files`, the names of the files in
/// `/system/fonts`: a regular Noto font for each script, in the order to load
/// them. The text system tries them in that order, so symbols come first,
/// which more people use than any one of the other scripts.
///
/// Color emoji fonts are left out. They need a check of their own.
pub(crate) fn fallback_fonts(files: &[String]) -> Vec<String> {
    let has_family = |family: &str| files.iter().any(|file| self::family(file) == family);
    let mut fonts: Vec<String> = files
        .iter()
        .filter(|file| {
            let family = family(file);
            let style = &file[family.len()..];
            [".ttf", ".otf", ".ttc"].iter().any(|end| file.ends_with(end))
                && family.starts_with("Noto")
                && !family.starts_with("NotoColorEmoji")
                && !OTHER_STYLES.iter().any(|other| style.contains(other))
                // The same letters again, squeezed into the height of a line.
                && !family.strip_suffix("UI").is_some_and(has_family)
                // The same letters again, with serifs.
                && !family
                    .strip_prefix("NotoSerif")
                    .is_some_and(|script| has_family(&format!("NotoSans{script}")))
        })
        .cloned()
        .collect();
    fonts.sort_by_key(|file| (!file.starts_with("NotoSansSymbols"), file.clone()));
    fonts
}

/// The part of a font file's name before its style: `NotoSansThai` of
/// `NotoSansThai-Regular.ttf`.
fn family(file: &str) -> &str {
    file.split(['-', '.']).next().unwrap_or(file)
}

#[cfg(test)]
mod tests {
    use super::fallback_fonts;

    fn picked(files: &[&str]) -> Vec<String> {
        fallback_fonts(
            &files
                .iter()
                .map(|file| file.to_string())
                .collect::<Vec<_>>(),
        )
    }

    #[test]
    fn symbols_come_first() {
        assert_eq!(
            picked(&[
                "NotoSansAdlam-VF.ttf",
                "NotoNaskhArabic-Regular.ttf",
                "NotoSansSymbols-Regular-Subsetted.ttf",
            ]),
            [
                "NotoSansSymbols-Regular-Subsetted.ttf",
                "NotoNaskhArabic-Regular.ttf",
                "NotoSansAdlam-VF.ttf",
            ]
        );
    }

    #[test]
    fn a_script_has_one_font() {
        assert_eq!(
            picked(&[
                "NotoSansKhmer-VF.ttf",
                "NotoSansKhmerUI-Bold.ttf",
                "NotoSansKhmerUI-Regular.ttf",
                "NotoSansThai-Bold.ttf",
                "NotoSansThai-Regular.ttf",
                "NotoSerifKhmer-Bold.otf",
                "NotoSerifKhmer-Regular.otf",
            ]),
            ["NotoSansKhmer-VF.ttf", "NotoSansThai-Regular.ttf"]
        );
    }

    #[test]
    fn a_script_with_only_a_serif_font_keeps_it() {
        assert_eq!(
            picked(&["NotoSerifHentaigana.ttf", "NotoSerifTibetan-VF.ttf"]),
            ["NotoSerifHentaigana.ttf", "NotoSerifTibetan-VF.ttf"]
        );
    }

    #[test]
    fn emoji_and_other_fonts_are_left_out() {
        assert!(
            picked(&[
                "NotoColorEmoji.ttf",
                "NotoColorEmojiFlags.ttf",
                "Roboto-Regular.ttf",
                "NotoSans.txt",
            ])
            .is_empty()
        );
    }
}
