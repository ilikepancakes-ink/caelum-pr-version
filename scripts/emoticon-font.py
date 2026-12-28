#!/usr/bin/env python3
"""Writes the fonts in crates/caelum-ui/assets/emoticon, which draw nothing.

GPUI lays out text without pictures in it, so what is a picture among words is
laid out as text in one of these fonts, with the picture painted over it. Their
vertical metrics are Inter's, so a line holding one is as tall as any other.

CaelumEmoticon.ttf is for custom emoji, laid out as their `:shortcode:`. The
printable ASCII characters take no room but the colon, which takes 0.7 em, so a
shortcode makes room for a picture as tall as a line of text, whatever its
length.

CaelumRoom.ttf is for pictures of any width, such as formulas. Text is laid out
as other characters of this font, as many and as many bytes long, of which two
take the room (see `crates/caelum-ui/src/room.rs`). Lines cannot break between
any of them, nor would they beside a letter: all are letters to Unicode's line
breaking (class AL), or digits.

    scripts/emoticon-font.py
"""

import struct
from pathlib import Path

OUT = Path(__file__).resolve().parent.parent / "crates/caelum-ui/assets/emoticon"

UNITS_PER_EM = 2048
# Inter's, from its hhea and OS/2 tables.
ASCENDER, DESCENDER = 1984, -494
# Two colons: 1.4 em, a 20 px line at 14 px text.
COLON = 1434


# What each character takes, by font family.
EMOTICON = {chr(c): COLON if chr(c) == ":" else 0 for c in range(0x21, 0x7F)}
# Halves of an em up to 12, the first of which is for the characters that take
# no room, and 64ths of one from 16 to 63.
COARSE = "ABCDEFGHIJKLMNOPQRSTUVWXY"
FINE = "Zabcdefghijklmnopqrstuvwxyz0123456789#&*<=>@^_`~"
ROOM = {c: i * UNITS_PER_EM // 2 for i, c in enumerate(COARSE)}
ROOM |= {c: (16 + i) * UNITS_PER_EM // 64 for i, c in enumerate(FINE)}
# Characters of two, three and four bytes that take none.
ROOM |= {"\u0101": 0, "\u1d00": 0, "\U00010280": 0}


def checksum(data: bytes) -> int:
    data += b"\0" * (-len(data) % 4)
    return sum(struct.unpack(f">{len(data) // 4}I", data)) & 0xFFFFFFFF


def head() -> bytes:
    return struct.pack(
        ">IIIIHHqqhhhhHHhhh",
        0x00010000,  # version
        0x00010000,  # fontRevision 1.0
        0,  # checkSumAdjustment, set once the whole font is known
        0x5F0F3CF5,  # magicNumber
        0x0003,  # flags: baseline at y=0, left sidebearing at x=0
        UNITS_PER_EM,
        0,  # created
        0,  # modified
        0, 0, 0, 0,  # bounding box: no glyph draws anything
        0,  # macStyle
        8,  # lowestRecPPEM
        2,  # fontDirectionHint
        0,  # indexToLocFormat: short offsets
        0,  # glyphDataFormat
    )


def hhea(advances: list[int]) -> bytes:
    return struct.pack(
        ">IhhhHhhhhhhhhhhhH",
        0x00010000,
        ASCENDER,
        DESCENDER,
        0,  # lineGap
        max(advances),
        0, 0, 0,  # min left and right sidebearings, xMaxExtent
        1, 0, 0,  # caret slope rise, run, offset
        0, 0, 0, 0,  # reserved
        0,  # metricDataFormat
        len(advances),  # numberOfHMetrics
    )


def hmtx(advances: list[int]) -> bytes:
    return b"".join(struct.pack(">Hh", advance, 0) for advance in advances)


def maxp(glyphs: int) -> bytes:
    # Version 1.0, for TrueType outlines; nothing to hint.
    return struct.pack(">IH13H", 0x00010000, glyphs, 0, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0)


def glyf_loca(glyphs: int) -> tuple[bytes, bytes]:
    # .notdef has no contours; every other glyph has no outline at all.
    notdef = struct.pack(">hhhhhH", 0, 0, 0, 0, 0, 0)
    offsets = [0] + [len(notdef) // 2] * glyphs
    return notdef, struct.pack(f">{len(offsets)}H", *offsets)


def cmap(codes: list[int]) -> bytes:
    # One segment for each range without gaps. Glyph 0 is .notdef; those of
    # the characters come after it in their order.
    segments = [
        (c, next(e for e in codes if e >= c and e + 1 not in codes), codes.index(c) + 1)
        for c in codes
        if c - 1 not in codes
    ]
    short = [segment for segment in segments if segment[1] <= 0xFFFF]
    # Format 4, for the characters it can name.
    starts = [start for start, _, _ in short] + [0xFFFF]
    ends = [end for _, end, _ in short] + [0xFFFF]
    deltas = [(glyph - start) & 0xFFFF for start, _, glyph in short] + [1]
    seg_count = len(ends)
    search_range = 2 * 2 ** (seg_count.bit_length() - 1)
    subtable = struct.pack(
        ">7H",
        4,
        16 + 8 * seg_count,
        0,
        seg_count * 2,
        search_range,
        seg_count.bit_length() - 1,
        seg_count * 2 - search_range,
    )
    subtable += struct.pack(f">{seg_count}H", *ends) + b"\0\0"
    subtable += struct.pack(f">{seg_count}H", *starts)
    subtable += struct.pack(f">{seg_count}H", *deltas)
    subtable += struct.pack(f">{seg_count}H", *[0] * seg_count)
    if short == segments:
        # Unicode BMP and Windows Unicode BMP, both to the one subtable.
        header = struct.pack(">HH", 0, 2)
        header += struct.pack(">HHI", 0, 3, 20) + struct.pack(">HHI", 3, 1, 20)
        return header + subtable
    # Format 12, for all of them.
    full = struct.pack(">HHIII", 12, 0, 16 + 12 * len(segments), 0, len(segments))
    full += b"".join(struct.pack(">III", *segment) for segment in segments)
    header = struct.pack(">HH", 0, 4)
    after = 36 + len(subtable)
    header += struct.pack(">HHI", 0, 3, 36) + struct.pack(">HHI", 0, 4, after)
    header += struct.pack(">HHI", 3, 1, 36) + struct.pack(">HHI", 3, 10, after)
    return header + subtable + full


def os2(advances: list[int], codes: list[int]) -> bytes:
    return struct.pack(
        ">HhHHH" + "h" * 11 + "10s" + "4I" + "4s" + "3H" + "3h" + "2H" + "2I" + "2h" + "3H",
        4,  # version
        sum(advances) // len(advances),  # xAvgCharWidth
        400,  # usWeightClass
        5,  # usWidthClass
        0,  # fsType: installable
        1331, 1229, 0, 154,  # subscript
        1331, 1229, 0, 717,  # superscript
        102, 543,  # strikeout
        0,  # sFamilyClass
        bytes(10),  # panose
        1, 0, 0, 0,  # ulUnicodeRange: Basic Latin
        b"NONE",
        0x00C0,  # fsSelection: REGULAR, USE_TYPO_METRICS, as Inter's
        codes[0],
        min(codes[-1], 0xFFFF),
        ASCENDER,
        DESCENDER,
        0,  # sTypoLineGap
        ASCENDER,  # usWinAscent
        -DESCENDER,  # usWinDescent
        1, 0,  # ulCodePageRange: Latin 1
        1118, 1490,  # sxHeight, sCapHeight
        0,  # usDefaultChar
        0x20,  # usBreakChar
        0,  # usMaxContext
    )


def name(family: str) -> bytes:
    names = {
        1: family,
        2: "Regular",
        3: f"{family} Regular",
        4: family,
        5: "Version 1.000",
        6: family.replace(" ", "") + "-Regular",
    }
    records, strings = b"", b""
    for name_id, text in sorted(names.items()):
        encoded = text.encode("utf-16-be")
        records += struct.pack(">6H", 3, 1, 0x409, name_id, len(encoded), len(strings))
        strings += encoded
    return struct.pack(">3H", 0, len(names), 6 + len(records)) + records + strings


def post() -> bytes:
    # Version 3: no glyph names.
    return struct.pack(">IIhhIIIII", 0x00030000, 0, -150, 100, 0, 0, 0, 0, 0)


def font(family: str, characters: dict[str, int]) -> bytes:
    codes = sorted(map(ord, characters))
    advances = [0] + [characters[chr(code)] for code in codes]
    glyf, loca = glyf_loca(len(advances))
    tables = {
        b"OS/2": os2(advances, codes),
        b"cmap": cmap(codes),
        b"glyf": glyf,
        b"head": head(),
        b"hhea": hhea(advances),
        b"hmtx": hmtx(advances),
        b"loca": loca,
        b"maxp": maxp(len(advances)),
        b"name": name(family),
        b"post": post(),
    }
    count = len(tables)
    search_range = 16 * 2 ** (count.bit_length() - 1)
    directory = struct.pack(
        ">IHHHH", 0x00010000, count, search_range, count.bit_length() - 1, count * 16 - search_range
    )
    offset = len(directory) + 16 * count
    records, body = b"", b""
    head_at = 0
    for tag, data in sorted(tables.items()):
        if tag == b"head":
            head_at = offset + len(body)
        records += struct.pack(">4sIII", tag, checksum(data), offset + len(body), len(data))
        body += data + b"\0" * (-len(data) % 4)
    whole = bytearray(directory + records + body)
    adjustment = (0xB1B0AFBA - checksum(bytes(whole))) & 0xFFFFFFFF
    whole[head_at + 8 : head_at + 12] = struct.pack(">I", adjustment)
    return bytes(whole)


if __name__ == "__main__":
    OUT.mkdir(parents=True, exist_ok=True)
    for family, characters in {"Caelum Emoticon": EMOTICON, "Caelum Room": ROOM}.items():
        path = OUT / f"{family.replace(' ', '')}.ttf"
        path.write_bytes(font(family, characters))
        print(f"wrote {path}")
