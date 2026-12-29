# gpui_platform_web 0.3.0, patched for Caelum

Upstream: <https://crates.io/crates/gpui_platform_web> (Apache-2.0). The workspace
uses this copy through `[patch.crates-io]`.
Every change is in `patches/gpui_platform_web.patch`, which `scripts/vendor.py` checks and
applies.

The patch keeps emojis whole in Firefox on Android. GPUI draws what its own
fonts lack on a canvas just as large as the browser's `measureText` says the
text is. For a font with an `sbix` table, such as the 3D Noto Color Emoji of
newer Android versions, Firefox (162) reports the picture half an em higher
than it draws it, so the lower part of every emoji was cut off. The bounds of
color glyphs now always take in the space around the baseline that emojis fill
(`with_color_ink` in `color_ink.rs`, used by `glyph_raster_bounds`).

Drop this patch when Firefox measures such fonts right, or when upstream no
longer relies on it.
