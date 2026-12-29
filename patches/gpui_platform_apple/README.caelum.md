# gpui_platform_apple 0.3.0, patched for Caelum

Upstream: <https://crates.io/crates/gpui_platform_apple> (Apache-2.0). The workspace
uses this copy through `[patch.crates-io]`; it must stay at the version the
other GPUI crates pin.
Every change is in `patches/gpui_platform_apple.patch`, which `scripts/vendor.py` checks and
applies.

The patch draws emojis with an emoji font that the app brings. A font's
fallbacks are handed to Core Text by their names, and it looks for those among
the system's fonts, not among those of `add_fonts`. Emojis were therefore
always Apple's. `layout_line` in `text_system.rs` now lays emojis out as runs
of their own in the first fallback that the app added and that has colors
(`added_emoji_font` and `with_emoji_runs`). Which parts of a text those are is
decided by `crates/caelum-emoji-runs`, which has the tests. The height of a line
remains that of the text's own fonts. Emojis that the app's font lacks are left
to Core Text, as before.

Drop this patch when upstream finds fallbacks among the fonts that were added,
and prefers them for emojis.
