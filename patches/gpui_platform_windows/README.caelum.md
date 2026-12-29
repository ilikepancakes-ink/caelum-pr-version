# gpui_platform_windows 0.3.0, patched for Caelum

Upstream: <https://crates.io/crates/gpui_platform_windows> (Apache-2.0). The workspace
uses this copy through `[patch.crates-io]`; it must stay at the version the
other GPUI crates pin.
Every change is in `patches/gpui_platform_windows.patch`, which `scripts/vendor.py` checks
and applies.

The patch draws emojis with an emoji font that the app brings.
`generate_font_fallbacks` looks for a font's fallbacks among the system's fonts
only, not among those of `add_fonts`. Emojis were therefore always those of
Segoe UI Emoji. `layout_line_without_separators` in `direct_write.rs` now sets
emojis in the first fallback that the app added and that has colors
(`EmojiFont` and `set_emoji_fonts`). Which parts of a text those are is decided
by `crates/caelum-emoji-runs`, which has the tests. The height of a line remains
that of the text's own fonts. Emojis that the app's font lacks are left to
DirectWrite, as before.

The font has to be in the COLR format, version 0: GPUI draws no others on
Windows.

Drop this patch when upstream finds fallbacks among the fonts that were added,
and prefers them for emojis.
