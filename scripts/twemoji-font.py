#!/usr/bin/env python3
"""Writes the emoji font in crates/caelum-ui/assets/twemoji, which every app has.

It is a Twemoji in layers of one color each (COLR version 0), the only color
format that all of GPUI's text systems draw: swash (Linux, Android, the
browser), Core Text (macOS) and DirectWrite (Windows). The font comes from
<https://github.com/reupen/colour-fonts>, made of the pictures of
<https://github.com/jdecked/twemoji>, both named below.

Its sequences for keycaps and the eye in a speech bubble leave out U+FE0F, as
Twemoji's file names do. HarfBuzz joins them regardless. Others need not, and
the font's own digits are empty, so this adds the sequences as they are written.

The picture of the watermelon is wider than high, and is as high as the others
in the font, so it came out larger than any. This makes it as wide as they are.

    python3 -m venv VENV && VENV/bin/pip install fonttools
    VENV/bin/python scripts/twemoji-font.py

After a change of version, see TWEMOJI in crates/caelum-ui/src/emoji_fonts.rs,
which its tests compare with the font, and scripts/licenses.py.
"""

import hashlib
import io
import sys
import urllib.request
from pathlib import Path

from fontTools.ttLib import TTFont
from fontTools.ttLib.tables.otTables import Ligature

URL = "https://github.com/reupen/colour-fonts/releases/download/twemoji%402.2.0/twemoji-colrv0.ttf"
SHA256 = "27206253cc9bc3bb597eb4815a216a9ad31ec45acbdbce7388dee8176890decd"
OUT = Path(__file__).resolve().parent.parent / "crates/caelum-ui/assets/twemoji/Twemoji.ttf"

SELECTOR = "\ufe0f"
WRITTEN = [f"{key}{SELECTOR}\u20e3" for key in "#*0123456789"]
WRITTEN.append(f"\U0001f441{SELECTOR}\u200d\U0001f5e8{SELECTOR}")

WATERMELON = 0x1F349


def fit(font, glyph, like):
    """Makes the picture of `glyph` as wide as that of `like`."""
    layers = font["COLR"].ColorLayers
    names = {glyph} | {layer.name for layer in layers[glyph]}
    others = {layer.name for base in layers if base != glyph for layer in layers[base]}
    if shared := names & others:
        sys.exit(f"other emojis use {shared} too")
    metrics, outlines = font["hmtx"].metrics, font["glyf"]
    width = metrics[like][0]
    scale = width / metrics[glyph][0]
    middle = (font["hhea"].ascent + font["hhea"].descent) / 2
    for name in names:
        outline = outlines[name]
        if outline.isComposite():
            sys.exit(f"{name} is made of other outlines")
        if outline.numberOfContours:
            outline.coordinates.translate((0, -middle))
            outline.coordinates.scale((scale, scale))
            outline.coordinates.translate((0, middle))
            outline.coordinates.toInt()
            outline.recalcBounds(outlines)
        metrics[name] = (width, getattr(outline, "xMin", 0))


def main():
    with urllib.request.urlopen(URL, timeout=120) as response:
        original = response.read()
    if (found := hashlib.sha256(original).hexdigest()) != SHA256:
        sys.exit(f"checksum is {found}, not {SHA256}")
    font = TTFont(io.BytesIO(original), recalcTimestamp=False)
    glyphs = font.getBestCmap()
    tables = [
        getattr(table, "ExtSubTable", table).ligatures
        for lookup in font["GSUB"].table.LookupList.Lookup
        for table in lookup.SubTable
    ]
    for text in WRITTEN:
        first, *rest = (glyphs[ord(c)] for c in text)
        short = [glyphs[ord(c)] for c in text[1:] if c != SELECTOR]
        ligatures, known = next(
            (table[first], ligature)
            for table in tables
            for ligature in table.get(first, [])
            if ligature.Component == short
        )
        added = Ligature()
        added.Component = rest
        added.LigGlyph = known.LigGlyph
        # The longest first, as the first that fits is taken.
        ligatures.insert(0, added)
        ligatures.sort(key=lambda ligature: -len(ligature.Component))
    fit(font, glyphs[WATERMELON], glyphs[ord("😀")])
    OUT.parent.mkdir(parents=True, exist_ok=True)
    font.save(OUT)
    print(f"{OUT}: {OUT.stat().st_size} bytes")


main()
