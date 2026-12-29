// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The HTML of a formatted Matrix message as [`Rich`] text.
//!
//! Only what the Matrix spec suggests clients send is kept: paragraphs,
//! headings, quotes, lists, tables, code, bold, italic, underlined, struck,
//! raised and lowered text, colours, links, custom emoji, pictures, formulas
//! and foldable details. Anything else shows as its text. The reply fallback (`<mx-reply>`) is dropped, as replies show
//! their original separately.

use std::sync::Arc;

use caelum_core::markup::{Block, BlockKind, Cell, Rich, Span, Style, TextPicture};
use ruma_html::{Html, NodeData, NodeRef, SanitizerConfig};

/// Escapes text for HTML, as the Markdown renderer does.
pub fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The text of escaped HTML.
pub fn unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

/// `html` with the text marked `||like this||` hidden until readers ask for
/// it (`data-mx-spoiler`), or `None` when nothing in it is marked. Code
/// keeps its marks.
pub fn hide_marked(html: &str) -> Option<String> {
    // The text outside tags and code, and where each byte of it is in
    // `html`. Everything between two marks is hidden, whatever its tags.
    let mut text = String::new();
    let mut places = Vec::new();
    let mut code = 0usize;
    let mut at = 0;
    while at < html.len() {
        if html[at..].starts_with('<') {
            let end = html[at..].find('>').map_or(html.len(), |e| at + e + 1);
            match tag_name(&html[at..end]) {
                ("code" | "pre", false) => code += 1,
                ("code" | "pre", true) => code = code.saturating_sub(1),
                _ => {}
            }
            at = end;
            continue;
        }
        let end = html[at..].find('<').map_or(html.len(), |e| at + e);
        // Code holds no marks, yet is there to be hidden.
        let shown = match code {
            0 => html[at..end].to_owned(),
            _ => "x".repeat(end - at),
        };
        text.push_str(&shown);
        places.extend(at..end);
        at = end;
    }
    let marked = caelum_core::markup::marked_spoilers(&text);
    if marked.is_empty() {
        return None;
    }
    let mark = caelum_core::markup::SPOILER_MARK.len();
    let mut out = String::new();
    let mut from = 0;
    for range in marked {
        let (open, close) = (places[range.start], places[range.end - mark]);
        out.push_str(&html[from..open]);
        hide(&html[open + mark..close], &mut out);
        from = close + mark;
    }
    out.push_str(&html[from..]);
    Some(out)
}

/// Appends `html` hidden: in one piece where its tags are balanced, else
/// each piece of text on its own, so that tags stay nested.
fn hide(html: &str, out: &mut String) {
    const OPEN: &str = "<span data-mx-spoiler>";
    const CLOSE: &str = "</span>";
    let mut pieces = Vec::new();
    let mut at = 0;
    while at < html.len() {
        let end = if html[at..].starts_with('<') {
            html[at..].find('>').map_or(html.len(), |e| at + e + 1)
        } else {
            html[at..].find('<').map_or(html.len(), |e| at + e)
        };
        pieces.push(&html[at..end]);
        at = end;
    }
    let mut depth = 0i32;
    let mut inline = true;
    for piece in pieces.iter().filter(|p| p.starts_with('<')) {
        let (name, closes) = tag_name(piece);
        // A paragraph or list inside a span is not valid HTML.
        inline &= matches!(
            name,
            "a" | "b"
                | "strong"
                | "i"
                | "em"
                | "u"
                | "del"
                | "s"
                | "sup"
                | "sub"
                | "code"
                | "br"
                | "img"
                | "span"
        );
        if !matches!(name, "br" | "img" | "hr") {
            depth += if closes { -1 } else { 1 };
        }
        inline &= depth >= 0;
    }
    if inline && depth == 0 {
        out.push_str(OPEN);
        out.push_str(html);
        out.push_str(CLOSE);
        return;
    }
    for piece in pieces {
        if piece.starts_with('<') || piece.trim().is_empty() {
            out.push_str(piece);
        } else {
            out.push_str(OPEN);
            out.push_str(piece);
            out.push_str(CLOSE);
        }
    }
}

/// The name of a tag such as `<b>`, `</b>` or `<br />`, and whether it
/// closes an element.
fn tag_name(tag: &str) -> (&str, bool) {
    let inner = tag.trim_start_matches('<');
    let closes = inner.starts_with('/');
    let inner = inner.trim_start_matches('/');
    let end = inner
        .find(|c: char| !c.is_ascii_alphanumeric())
        .unwrap_or(inner.len());
    (&inner[..end], closes)
}

/// Elements inside of more others than this are left out, as the Matrix spec
/// suggests.
const DEEPEST: u32 = 100;

/// `html` as rich text, or `None` when it has no text at all.
pub fn rich(html: &str) -> Option<Rich> {
    let html = Html::parse(html);
    // The builder calls itself for each level, which a stranger could make
    // too many of. The SDK did this to messages, but not to topics.
    html.sanitize_with(&SanitizerConfig::new().max_depth(DEEPEST));
    let mut builder = Builder::default();
    for node in html.children() {
        builder.node(&node);
    }
    builder.flush();
    let mut blocks = builder.blocks;
    for block in &mut blocks {
        block.find_links();
    }
    (!blocks.is_empty()).then_some(Rich { blocks })
}

#[derive(Default)]
struct Builder {
    blocks: Vec<Block>,
    text: String,
    spans: Vec<Span>,
    /// Inline styles open now, and where in `text` they started.
    open: Vec<(Style, usize)>,
    /// Block kinds open now, innermost last.
    kinds: Vec<BlockKind>,
    /// Inside `<pre>`: whitespace counts.
    pre: usize,
    /// The numbering of each list open now: `None` for bullets.
    lists: Vec<Option<u32>>,
    /// Inside a `<summary>`, which is one block whatever is in it.
    summary: bool,
    /// The `<details>` open now.
    depth: usize,
    /// The cell being written, of the outermost table: one inside of it
    /// shows as lines of text.
    cell: Option<Cell>,
    /// The tables so far, that one included.
    tables: usize,
}

impl Builder {
    fn kind(&self) -> BlockKind {
        if self.pre > 0 {
            return BlockKind::Code;
        }
        self.kinds.last().copied().unwrap_or(BlockKind::Paragraph)
    }

    /// Ends the block being written, carrying open styles into the next.
    fn flush(&mut self) {
        let trimmed = if self.pre > 0 {
            self.text.trim_end_matches('\n').len()
        } else {
            self.text.trim_end().len()
        };
        self.text.truncate(trimmed);
        for (style, start) in &mut self.open {
            if *start < self.text.len() {
                self.spans.push(Span {
                    range: *start..self.text.len(),
                    style: style.clone(),
                });
            }
            *start = 0;
        }
        if !self.text.is_empty() {
            let kind = self.kind();
            let mut spans = std::mem::take(&mut self.spans);
            spans.retain(|s| s.range.end <= self.text.len() && !s.range.is_empty());
            spans.sort_by_key(|s| (s.range.start, s.range.end));
            // Paragraphs in a row of the same kind read as one block with
            // a blank line between, so a quote of two paragraphs keeps one
            // bar beside it.
            let block = Block {
                kind,
                text: std::mem::take(&mut self.text),
                spans,
                depth: self.depth,
                cell: self.cell,
            };
            match self.blocks.last_mut() {
                Some(last)
                    if last.kind == kind
                        && last.depth == self.depth
                        && last.cell == self.cell
                        && last.figure().is_none()
                        && block.figure().is_none()
                        && !matches!(kind, BlockKind::Code | BlockKind::Summary { .. }) =>
                {
                    let shift = last.text.len() + 2;
                    last.text.push_str("\n\n");
                    last.text.push_str(&block.text);
                    last.spans.extend(block.spans.into_iter().map(|mut s| {
                        s.range = s.range.start + shift..s.range.end + shift;
                        s
                    }));
                }
                _ => self.blocks.push(block),
            }
        }
        self.text.clear();
        self.spans.clear();
    }

    fn push_text(&mut self, text: &str) {
        if self.pre > 0 {
            self.text.push_str(text);
            return;
        }
        for c in text.chars() {
            if c.is_whitespace() {
                if !self.text.is_empty() && !self.text.ends_with([' ', '\n']) {
                    self.text.push(' ');
                }
            } else {
                self.text.push(c);
            }
        }
    }

    fn line_break(&mut self) {
        while self.text.ends_with(' ') {
            self.text.pop();
        }
        self.text.push('\n');
    }

    fn block(&mut self, kind: Option<BlockKind>, children: impl FnOnce(&mut Self)) {
        if self.summary {
            self.push_text(" ");
            children(self);
            self.push_text(" ");
            return;
        }
        self.flush();
        if let Some(kind) = kind {
            self.kinds.push(kind);
        }
        children(self);
        self.flush();
        if kind.is_some() {
            self.kinds.pop();
        }
    }

    fn inline(&mut self, style: Style, children: impl FnOnce(&mut Self)) {
        self.open.push((style, self.text.len()));
        children(self);
        if let Some((style, start)) = self.open.pop()
            && start < self.text.len()
        {
            self.spans.push(Span {
                range: start..self.text.len(),
                style,
            });
        }
    }

    /// What takes a line of its own, `text` standing for it.
    fn figure(&mut self, text: &str, style: Style) {
        self.flush();
        self.text.push_str(text);
        self.spans.push(Span {
            range: 0..text.len(),
            style,
        });
        self.flush();
    }

    /// A formula (MSC2191), in `tex`: on a line of its own with `display`,
    /// else among words. Where it cannot be drawn, what its sender wrote for
    /// clients that show none.
    fn formula(&mut self, tex: &str, display: bool, node: &NodeRef) {
        let own_line = display && !self.summary;
        let drawn = (self.pre == 0).then(|| crate::math::draw(tex, own_line));
        match drawn.flatten() {
            Some(formula) if !formula.own_line => {
                let text = nameable(&formula.tex, ['{', '}']);
                self.inline(Style::Math(formula), |b| b.push_text(&text));
            }
            Some(formula) if !self.summary => {
                let text = formula.tex.clone();
                self.figure(&text, Style::Math(formula));
            }
            _ if !has_text(node) => self.push_text(tex),
            _ if display => self.block(None, |b| b.children(node)),
            _ => self.children(node),
        }
    }

    /// A picture in the text: on a line of its own if it is larger than
    /// words are.
    fn picture(&mut self, key: String, name: &str, size: [Option<u32>; 2]) {
        let [width, height] = size;
        let small = height.or(width).is_some_and(|side| side <= SMALL_PICTURE);
        if self.pre > 0 || (self.summary && !small) {
            return self.push_text(name);
        }
        let name = match name.split_whitespace().collect::<Vec<_>>().join(" ") {
            name if name.is_empty() => "Picture".to_owned(),
            name => name,
        };
        let style = Style::Picture(Arc::new(TextPicture {
            key,
            own_line: !small,
            width,
            height,
        }));
        if small {
            let text = nameable(&name, ['[', ']']);
            self.inline(style, |b| b.push_text(&text));
        } else {
            self.figure(&name, style);
        }
    }

    /// `<details>`: its summary, and what that unfolds.
    fn details(&mut self, node: &NodeRef, open: bool) {
        let is_summary = |child: &NodeRef| {
            let element = child.as_element();
            element.is_some_and(|element| &*element.name.local == "summary")
        };
        let summary = node.children().find(is_summary);
        self.flush();
        let before = self.blocks.len();
        self.block(Some(BlockKind::Summary { open }), |b| {
            b.summary = true;
            if let Some(summary) = summary {
                b.children(&summary);
            }
            if b.blocks.len() == before && b.text.trim().is_empty() {
                b.text.clear();
                // As browsers call it.
                b.push_text("Details");
            }
            b.summary = false;
        });
        self.depth += 1;
        for child in node.children().filter(|child| !is_summary(child)) {
            self.node(&child);
        }
        self.flush();
        self.depth -= 1;
    }

    /// `<table>`: its caption, and then its cells.
    fn table(&mut self, node: &NodeRef) {
        let parts = |node: &NodeRef, names: &[&str]| -> Vec<NodeRef> {
            let named = |child: &NodeRef| {
                let element = child.as_element();
                element.is_some_and(|element| names.contains(&&*element.name.local))
            };
            node.children().filter(named).collect()
        };
        let mut rows = Vec::new();
        for part in parts(node, &["thead", "tbody", "tfoot", "tr"]) {
            let own_row = part
                .as_element()
                .is_some_and(|part| &*part.name.local == "tr");
            match own_row {
                true => rows.push(part),
                false => rows.extend(parts(&part, &["tr"])),
            }
        }
        let rows: Vec<_> = rows.iter().map(|row| parts(row, &["td", "th"])).collect();
        self.flush();
        for caption in parts(node, &["caption"]) {
            self.block(None, |b| b.children(&caption));
        }
        // More than anyone would read, and slow to lay out.
        let as_text = rows.iter().map(Vec::len).sum::<usize>() > MOST_CELLS
            || rows.iter().any(|row| row.len() > MOST_COLUMNS);
        let table = self.tables;
        self.tables += 1;
        for (row, cells) in rows.iter().enumerate() {
            for (column, node) in cells.iter().enumerate() {
                let header = node
                    .as_element()
                    .is_some_and(|cell| &*cell.name.local == "th");
                if as_text {
                    // Its cells beside each other.
                    self.push_text(" ");
                } else {
                    self.cell = Some(Cell {
                        table,
                        row,
                        column,
                        header,
                    });
                }
                self.children(node);
                if !as_text {
                    self.flush();
                }
            }
            self.flush();
        }
        self.cell = None;
    }

    /// Text in the colors an element gives, if any.
    fn colored(&mut self, color: Option<u32>, on: Option<u32>, children: impl FnOnce(&mut Self)) {
        match (color, on) {
            (Some(color), on) => {
                self.inline(Style::Color(color), |b| b.colored(None, on, children));
            }
            (None, Some(on)) => self.inline(Style::Background(on), children),
            (None, None) => children(self),
        }
    }

    fn children(&mut self, node: &NodeRef) {
        for child in node.children() {
            self.node(&child);
        }
    }

    fn node(&mut self, node: &NodeRef) {
        let element = match node.data() {
            NodeData::Text(text) => {
                let text = text.borrow().to_string();
                self.push_text(&text);
                return;
            }
            NodeData::Element(element) => element,
            NodeData::Document => {
                self.children(node);
                return;
            }
            NodeData::Other => return,
        };
        let name = element.name.local.to_string();
        let attr = |key: &str| {
            element
                .attrs
                .borrow()
                .iter()
                .find(|a| &*a.name.local == key)
                .map(|a| a.value.to_string())
        };
        match name.as_str() {
            "mx-reply" | "script" | "style" | "head" => {}
            "br" => self.line_break(),
            "span" | "div" if let Some(tex) = attr("data-mx-maths") => {
                self.formula(&tex, name == "div", node)
            }
            "table" if !self.summary && self.cell.is_none() => self.table(node),
            "p" | "div" | "table" | "caption" | "tr" | "hr" => {
                self.block(None, |b| b.children(node))
            }
            "td" | "th" => {
                self.push_text(" ");
                self.children(node);
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.block(Some(BlockKind::Heading), |b| b.children(node))
            }
            "blockquote" => self.block(Some(BlockKind::Quote), |b| b.children(node)),
            "details" if !self.summary => self.details(node, attr("open").is_some()),
            "pre" if !self.summary => {
                self.flush();
                self.pre += 1;
                self.children(node);
                self.flush();
                self.pre -= 1;
            }
            "ul" | "ol" => {
                let start = attr("start").and_then(|s| s.parse().ok()).unwrap_or(1);
                self.lists.push((name == "ol").then_some(start));
                self.block(None, |b| b.children(node));
                self.lists.pop();
            }
            "li" => {
                // Each item starts its own line in the list's block.
                if !self.text.is_empty() {
                    self.line_break();
                }
                let depth = self.lists.len().saturating_sub(1);
                self.text.push_str(&"    ".repeat(depth));
                let marker = match self.lists.last_mut() {
                    Some(Some(n)) => {
                        let marker = format!("{n}. ");
                        *n += 1;
                        marker
                    }
                    _ => "• ".to_owned(),
                };
                self.text.push_str(&marker);
                self.children(node);
            }
            "b" | "strong" => self.inline(Style::Bold, |b| b.children(node)),
            "i" | "em" => self.inline(Style::Italic, |b| b.children(node)),
            "u" | "ins" => self.inline(Style::Underline, |b| b.children(node)),
            "del" | "s" | "strike" => self.inline(Style::Strike, |b| b.children(node)),
            "sup" => self.inline(Style::Superscript, |b| b.children(node)),
            "sub" => self.inline(Style::Subscript, |b| b.children(node)),
            "span" | "font" => {
                let text = attr("data-mx-color").or_else(|| {
                    // What most clients send, for `<font>` alone (MSC2422).
                    attr("color").filter(|_| name == "font")
                });
                let text = text.and_then(|value| color(&value));
                let on = attr("data-mx-bg-color").and_then(|value| color(&value));
                let spoiler = attr("data-mx-spoiler").filter(|_| name == "span");
                // Hidden text, under what it is about if the sender says so.
                if let Some(reason) = spoiler {
                    if !reason.trim().is_empty() {
                        self.push_text(&format!("({}) ", reason.trim()));
                    }
                    self.inline(Style::Spoiler, |b| {
                        b.colored(text, on, |b| b.children(node))
                    });
                } else {
                    self.colored(text, on, |b| b.children(node));
                }
            }
            "code" if self.pre == 0 => self.inline(Style::Code, |b| b.children(node)),
            "a" => match attr("href").filter(|h| is_web_link(h)) {
                Some(href) => self.inline(Style::Link(href), |b| b.children(node)),
                None => self.children(node),
            },
            "img" => {
                let alt = attr("alt").or_else(|| attr("title")).unwrap_or_default();
                // It shows as itself where it can, else as its text.
                match attr("src").filter(|src| src.starts_with("mxc://")) {
                    Some(src) if attr("data-mx-emoticon").is_some() => {
                        self.inline(Style::Emoticon(src), |b| b.push_text(&alt))
                    }
                    Some(src) => {
                        let side = |key| attr(key).and_then(|value| pixels(&value));
                        self.picture(src, &alt, [side("width"), side("height")])
                    }
                    None => self.push_text(&alt),
                }
            }
            _ => self.children(node),
        }
    }
}

/// Tables with more cells or columns than this show as lines of text.
const MOST_CELLS: usize = 600;
const MOST_COLUMNS: usize = 30;

/// Pictures up to this tall, in pixels, are among the words. Custom emoji
/// have this height where they are marked up as such.
const SMALL_PICTURE: u32 = 32;

/// A width or height as HTML writes it, in pixels: `32` or `32px`.
fn pixels(value: &str) -> Option<u32> {
    let value = value.trim();
    let number: f32 = value.strip_suffix("px").unwrap_or(value).parse().ok()?;
    (1. ..=10_000.).contains(&number).then_some(number as u32)
}

/// Whether there is any text in `node`.
fn has_text(node: &NodeRef) -> bool {
    node.children().any(|child| match child.data() {
        NodeData::Text(text) => !text.borrow().trim().is_empty(),
        _ => has_text(&child),
    })
}

/// `text` for what shows as a picture among words, in `marks` if it has no
/// ASCII: it takes some to make room for the picture.
fn nameable(text: &str, [open, close]: [char; 2]) -> String {
    if text.bytes().any(|b| b.is_ascii_graphic()) {
        text.to_owned()
    } else {
        format!("{open}{text}{close}")
    }
}

/// A color as HTML writes it, `#rrggbb`, `#rgb` or a name, as `0xRRGGBB`.
/// Of the names, those that people are likely to use.
fn color(value: &str) -> Option<u32> {
    let value = value.trim().to_ascii_lowercase();
    if let Some(digits) = value.strip_prefix('#') {
        if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let number = u32::from_str_radix(digits, 16).ok()?;
        return match digits.len() {
            6 => Some(number),
            // Each digit stands for two.
            3 => Some(((number & 0xf00) << 8 | (number & 0xf0) << 4 | number & 0xf) * 0x11),
            _ => None,
        };
    }
    const NAMES: [(&str, u32); 31] = [
        ("aqua", 0x00ffff),
        ("black", 0x000000),
        ("blue", 0x0000ff),
        ("brown", 0xa52a2a),
        ("crimson", 0xdc143c),
        ("cyan", 0x00ffff),
        ("darkblue", 0x00008b),
        ("darkgreen", 0x006400),
        ("darkred", 0x8b0000),
        ("fuchsia", 0xff00ff),
        ("gold", 0xffd700),
        ("gray", 0x808080),
        ("green", 0x008000),
        ("grey", 0x808080),
        ("indigo", 0x4b0082),
        ("lightblue", 0xadd8e6),
        ("lightgreen", 0x90ee90),
        ("lime", 0x00ff00),
        ("magenta", 0xff00ff),
        ("maroon", 0x800000),
        ("navy", 0x000080),
        ("olive", 0x808000),
        ("orange", 0xffa500),
        ("pink", 0xffc0cb),
        ("purple", 0x800080),
        ("red", 0xff0000),
        ("silver", 0xc0c0c0),
        ("teal", 0x008080),
        ("violet", 0xee82ee),
        ("white", 0xffffff),
        ("yellow", 0xffff00),
    ];
    let named = NAMES.iter().find(|(name, _)| *name == value);
    named.map(|(_, color)| *color)
}

/// Links that open in the browser or this app; others, such as
/// `javascript:`, show as text.
pub(crate) fn is_web_link(href: &str) -> bool {
    let lower = href.to_ascii_lowercase();
    ["https://", "http://", "mailto:", "matrix:"]
        .iter()
        .any(|scheme| lower.starts_with(scheme))
}

#[cfg(test)]
mod tests {
    use super::*;

    type Summary = Vec<(BlockKind, String, Vec<(String, Style)>)>;

    fn summary(rich: &Rich) -> Summary {
        rich.blocks
            .iter()
            .map(|b| {
                (
                    b.kind,
                    b.text.clone(),
                    b.spans
                        .iter()
                        .map(|s| (b.text[s.range.clone()].to_owned(), s.style.clone()))
                        .collect(),
                )
            })
            .collect()
    }

    #[test]
    fn custom_emoji_keep_their_picture_and_text() {
        let rich = rich(
            "Hi <img data-mx-emoticon src=\"mxc://example.org/blob\" alt=\":blob:\" height=\"32\"> \
             <img src=\"https://example.org/photo\" alt=\"a photo\">",
        )
        .unwrap();
        assert_eq!(
            summary(&rich),
            vec![(
                BlockKind::Paragraph,
                "Hi :blob: a photo".to_owned(),
                vec![(
                    ":blob:".to_owned(),
                    Style::Emoticon("mxc://example.org/blob".into())
                )]
            )]
        );
        let alone =
            super::rich("<img data-mx-emoticon src=\"mxc://example.org/blob\" alt=\":blob:\">")
                .unwrap();
        assert_eq!(
            alone.only_emoticons(),
            Some(vec![("mxc://example.org/blob", ":blob:")])
        );
    }

    #[test]
    fn nesting_has_an_end() {
        let nested = |tag: &str, levels: usize| [&format!("<{tag}>").repeat(levels), "x"].concat();
        let keeps = |html: &str| rich(html).is_some_and(|rich| rich.words().ends_with('x'));
        for tag in ["div", "ul", "details", r#"span data-mx-maths="\nope""#] {
            assert!(keeps(&nested(tag, 90)), "{tag}");
            // An event has room for many more, but this many used to be more
            // than the stack has room for.
            assert!(!keeps(&nested(tag, 3000)), "{tag}");
        }
    }

    /// The width and height a sender gives.
    type Wanted = [Option<u32>; 2];

    /// Each block's text, with the size its picture should have if it is one
    /// on its own, and the pictures among its words.
    fn pictures(html: &str) -> Vec<(String, Option<Wanted>, Vec<String>)> {
        let blocks = rich(html).unwrap().blocks.into_iter();
        let blocks = blocks.map(|block| {
            let size = block.figure().map(|style| match style {
                Style::Picture(picture) => [picture.width, picture.height],
                other => panic!("{other:?}"),
            });
            let among = block.spans.iter().filter_map(|span| match &span.style {
                Style::Picture(picture) if !picture.own_line => {
                    Some(block.text[span.range.clone()].to_owned())
                }
                _ => None,
            });
            (block.text.clone(), size, among.collect())
        });
        blocks.collect()
    }

    #[test]
    fn pictures_show_among_words_or_on_a_line_of_their_own() {
        let found = pictures(
            "New from <img src='mxc://e.org/face' alt='Ana' height='20px'>:\
             <br><img src='mxc://e.org/photo' alt=' the\n garden ' width='640' height='480'> nice \
             <img src='mxc://e.org/flag' alt='🎉' width='16'>",
        );
        let texts = |texts: &[&str]| texts.iter().map(|t| t.to_string()).collect::<Vec<_>>();
        assert_eq!(
            found,
            [
                ("New from Ana:".into(), None, texts(&["Ana"])),
                ("the garden".into(), Some([Some(640), Some(480)]), vec![]),
                // Some ASCII makes room for it.
                ("nice [🎉]".into(), None, texts(&["[🎉]"])),
            ]
        );
        // One without a size or a name, and odd sizes.
        for html in [
            "<img src='mxc://e.org/x'>",
            "<img src='mxc://e.org/x' width='' height='-3'>",
            "<img src='mxc://e.org/x' width='NaN' height='1e99'>",
        ] {
            assert_eq!(
                pictures(html),
                [("Picture".into(), Some([None, None]), vec![])],
                "{html}"
            );
        }
        // Only what is on the server: anything else would tell others that
        // the message was read.
        for html in [
            "<img src='https://e.org/x.png' alt='x'>",
            "<img alt='x'>",
            "<pre><img src='mxc://e.org/x' alt='x'></pre>",
        ] {
            assert_eq!(pictures(html), [("x".into(), None, vec![])], "{html}");
        }
        // Hidden, as what is around it.
        let hidden = rich("<span data-mx-spoiler><img src='mxc://e.org/x' alt='x'></span>");
        let hidden = hidden.unwrap();
        assert!(hidden.has_spoilers() && hidden.blocks[0].figure().is_some());
        assert_eq!(hidden.with_hidden_spoilers().blocks[0].figure(), None);
    }

    /// Each block's text, whether it is a formula on its own, and the
    /// formulas among its words.
    fn formulas(html: &str) -> Vec<(String, bool, Vec<String>)> {
        let blocks = rich(html).unwrap().blocks.into_iter();
        let blocks = blocks.map(|block| {
            let among = block.spans.iter().filter_map(|span| match &span.style {
                Style::Math(formula) if !formula.own_line => {
                    Some(block.text[span.range.clone()].to_owned())
                }
                _ => None,
            });
            let own_line = matches!(block.figure(), Some(Style::Math(_)));
            (block.text.clone(), own_line, among.collect())
        });
        blocks.collect()
    }

    #[test]
    fn formulas_show_among_words_or_on_a_line_of_their_own() {
        let found = formulas(
            "<p>So <span data-mx-maths='x^2'><code>x squared</code></span> is:</p>\
             <div data-mx-maths='\\frac{a}{b}\n = c'><code>a over b</code></div><p>Clear?</p>",
        );
        assert_eq!(
            found,
            [
                ("So x^2 is:".into(), false, vec!["x^2".to_owned()]),
                ("\\frac{a}{b}\n = c".into(), true, vec![]),
                ("Clear?".into(), false, vec![]),
            ]
        );
        // Among words, but too wide for that.
        let long = format!(
            "a <span data-mx-maths='{}'>x</span> b",
            "x+y+".repeat(20) + "z"
        );
        let found = formulas(&long);
        assert_eq!(found.len(), 3);
        assert!(found[1].1);
        // With no ASCII to make room with.
        assert_eq!(
            formulas("<span data-mx-maths='π'>pi</span>"),
            [("{π}".into(), false, vec!["{π}".to_owned()])]
        );
    }

    #[test]
    fn a_formula_that_cannot_be_drawn_shows_as_its_sender_wrote_it() {
        let text = |html: &str| {
            let found = formulas(html);
            assert!(found.iter().all(|(_, own, among)| !own && among.is_empty()));
            found.into_iter().map(|(text, ..)| text).collect::<Vec<_>>()
        };
        assert_eq!(
            text("is <span data-mx-maths='\\frac{'>a <b>half</b></span>?"),
            ["is a half?"]
        );
        assert_eq!(
            text("a<div data-mx-maths='\\nonsense{x}'>b</div>"),
            ["a\n\nb"]
        );
        // Nothing else to show.
        assert_eq!(text("<span data-mx-maths='\\frac{'></span>"), ["\\frac{"]);
        assert_eq!(
            text("<pre><span data-mx-maths='x^2'>x2</span></pre>"),
            ["x2"]
        );
    }

    #[test]
    fn inline_styles_and_links() {
        let rich = rich(
            "Hello <b>bold <i>both</i></b> and <a href=\"https://example.org\">a link</a> \
             <code>x &lt; y</code>",
        )
        .unwrap();
        assert_eq!(
            summary(&rich),
            vec![(
                BlockKind::Paragraph,
                "Hello bold both and a link x < y".to_owned(),
                vec![
                    ("bold both".to_owned(), Style::Bold),
                    ("both".to_owned(), Style::Italic),
                    (
                        "a link".to_owned(),
                        Style::Link("https://example.org".into())
                    ),
                    ("x < y".to_owned(), Style::Code),
                ]
            )]
        );
    }

    #[test]
    fn text_has_the_colors_its_sender_chose() {
        let rich = rich(
            "<font color=\"#FF8000\">one</font> <font data-mx-color=\"red\" color=\"blue\">two</font> \
             <span data-mx-color=\"#0f8\" data-mx-bg-color=\"#000000\">three</span> \
             <span color=\"red\">four</span> <font color=\"url(x)\">five</font>",
        )
        .unwrap();
        assert_eq!(
            summary(&rich),
            vec![(
                BlockKind::Paragraph,
                "one two three four five".to_owned(),
                vec![
                    ("one".to_owned(), Style::Color(0xff8000)),
                    ("two".to_owned(), Style::Color(0xff0000)),
                    ("three".to_owned(), Style::Background(0x000000)),
                    ("three".to_owned(), Style::Color(0x00ff88)),
                ]
            )]
        );
        for wrong in ["#12", "#12345", "#+12345", "#ééé", "rgb(1,2,3)", ""] {
            assert_eq!(color(wrong), None, "{wrong}");
        }
        let secret = super::rich("<span data-mx-spoiler data-mx-color=\"red\">win</span>");
        assert!(secret.unwrap().has_spoilers());
    }

    #[test]
    fn details_fold_away_under_their_summary() {
        let rich = rich(
            "<p>Build failed</p><details><summary>The <b>log</b><p>of it</p></summary>\
             <p>one</p><pre><code>two</code></pre>\
             <details open><p>three</p></details></details><p>Bye</p>",
        )
        .unwrap();
        let blocks: Vec<_> = rich
            .blocks
            .iter()
            .map(|b| (b.kind, b.depth, b.text.as_str()))
            .collect();
        let (folded, open) = (
            BlockKind::Summary { open: false },
            BlockKind::Summary { open: true },
        );
        assert_eq!(
            blocks,
            [
                (BlockKind::Paragraph, 0, "Build failed"),
                (folded, 0, "The log of it"),
                (BlockKind::Paragraph, 1, "one"),
                (BlockKind::Code, 1, "two"),
                (open, 1, "Details"),
                (BlockKind::Paragraph, 2, "three"),
                (BlockKind::Paragraph, 0, "Bye"),
            ]
        );
        assert_eq!(rich.blocks[1].spans.len(), 1);
        let shown = |turned: &[usize]| -> Vec<usize> {
            let shown = rich.unfolded(|ix| turned.contains(&ix));
            shown.map(|(ix, ..)| ix).collect()
        };
        assert_eq!(shown(&[]), [0, 1, 6]);
        assert_eq!(shown(&[1]), [0, 1, 2, 3, 4, 5, 6]);
        assert_eq!(shown(&[1, 4]), [0, 1, 2, 3, 4, 6]);
        assert_eq!(shown(&[4]), [0, 1, 6]);
    }

    #[test]
    fn underlined_raised_and_lowered_text() {
        let rich = rich("<u>H<sub>2</sub>O</u> is E=mc<sup>2</sup>").unwrap();
        assert_eq!(
            summary(&rich),
            vec![(
                BlockKind::Paragraph,
                "H2O is E=mc2".to_owned(),
                vec![
                    ("H2O".to_owned(), Style::Underline),
                    ("2".to_owned(), Style::Subscript),
                    ("2".to_owned(), Style::Superscript),
                ]
            )]
        );
    }

    /// Each block's text, and its table, row and column if it is in one.
    fn cells(html: &str) -> Vec<(String, Option<[usize; 3]>)> {
        let blocks = rich(html).unwrap().blocks.into_iter();
        let cell = |block: &Block| block.cell.map(|cell| [cell.table, cell.row, cell.column]);
        blocks
            .map(|block| (block.text.clone(), cell(&block)))
            .collect()
    }

    #[test]
    fn tables_keep_their_rows_and_columns() {
        let html = "Results:<table><caption>May</caption>\n\
             <thead>\n<tr><th>Who</th><th></th>\n<th>Won</th></tr></thead>\n\
             <tbody><tr><td><b>Ana</b></td><td></td><td><p>one</p><p>two</p></td></tr></tbody>\
             </table><table><tr><td>next</td></tr></table>Bye";
        let at = |table, row, column| Some([table, row, column]);
        assert_eq!(
            cells(html),
            [
                ("Results:\n\nMay".to_owned(), None),
                ("Who".to_owned(), at(0, 0, 0)),
                ("Won".to_owned(), at(0, 0, 2)),
                ("Ana".to_owned(), at(0, 1, 0)),
                ("one\n\ntwo".to_owned(), at(0, 1, 2)),
                ("next".to_owned(), at(1, 0, 0)),
                ("Bye".to_owned(), None),
            ]
        );
        let rich = rich(html).unwrap();
        let headers = rich.blocks.iter().filter(|block| {
            let cell = block.cell;
            cell.is_some_and(|cell| cell.header)
        });
        assert_eq!(headers.count(), 2);
        assert_eq!(rich.blocks[3].spans[0].style, Style::Bold);
    }

    #[test]
    fn cells_hold_blocks_of_any_kind_but_no_tables() {
        let html = "<blockquote><table><tr><td>a<pre>b</pre><ul><li>c</li><li>d</li></ul>\
             <table><tr><td>e</td><td>f</td></tr></table></td></tr></table></blockquote>";
        let blocks = rich(html).unwrap().blocks;
        assert!(blocks.iter().all(|block| block.cell.is_some()));
        let found: Vec<_> = blocks.iter().map(|b| (b.kind, b.text.as_str())).collect();
        assert_eq!(
            found,
            [
                (BlockKind::Quote, "a"),
                (BlockKind::Code, "b"),
                (BlockKind::Quote, "• c\n• d\n\ne f"),
            ]
        );
    }

    #[test]
    fn a_table_beyond_reason_shows_as_lines_of_text() {
        let row = |cells: usize| format!("<tr>{}</tr>", "<td>x</td>".repeat(cells));
        let table = |rows: usize, columns| format!("<table>{}</table>", row(columns).repeat(rows));
        assert_eq!(cells(&table(200, 3)).len(), 600);
        for html in [table(201, 3), table(1, 31)] {
            let found = cells(&html);
            assert!(found.iter().all(|(_, cell)| cell.is_none()));
            assert!(found[0].0.starts_with("x x x"), "{}", found[0].0);
        }
        // In what a part that unfolds is about.
        let summary = format!("<details><summary>{}</summary>y</details>", table(1, 2));
        assert_eq!(cells(&summary)[0], ("x x".to_owned(), None));
    }

    #[test]
    fn blocks_quotes_code_and_lists() {
        let rich = rich(
            "<mx-reply><blockquote>old</blockquote></mx-reply>\
             <p>First</p>\n<blockquote>\n<p>Quoted</p>\n</blockquote>\n\
             <pre><code>fn main() {\n    run();\n}\n</code></pre>\n\
             <ul>\n<li>one</li>\n<li>two</li>\n</ul>\n<ol start=\"3\"><li>three</li></ol>",
        )
        .unwrap();
        let kinds: Vec<_> = summary(&rich)
            .into_iter()
            .map(|(kind, text, _)| (kind, text))
            .collect();
        assert_eq!(
            kinds,
            vec![
                (BlockKind::Paragraph, "First".to_owned()),
                (BlockKind::Quote, "Quoted".to_owned()),
                (BlockKind::Code, "fn main() {\n    run();\n}".to_owned()),
                (BlockKind::Paragraph, "• one\n• two\n\n3. three".to_owned()),
            ]
        );
    }

    #[test]
    fn spoilers_are_hidden_with_their_reason_in_front() {
        let rich = rich(
            "So <span data-mx-spoiler=\"the end\">they <b>win</b></span> and \
             <span data-mx-spoiler>leave</span>",
        )
        .unwrap();
        assert_eq!(rich.blocks[0].text, "So (the end) they win and leave");
        assert_eq!(rich.masked_text(), "So (the end) [spoiler] and [spoiler]");
        assert!(!super::rich("<span>plain</span>").unwrap().has_spoilers());
    }

    #[test]
    fn marked_text_becomes_a_spoiler() {
        let hidden = |html| hide_marked(html);
        assert_eq!(
            hidden("so ||they <em>win</em>|| ok").as_deref(),
            Some("so <span data-mx-spoiler>they <em>win</em></span> ok")
        );
        assert_eq!(hidden("a || b || c"), None);
        // Code keeps its marks, but can be hidden.
        assert_eq!(hidden("<code>a||b||c</code>"), None);
        assert_eq!(
            hidden("||<code>x</code>||").as_deref(),
            Some("<span data-mx-spoiler><code>x</code></span>")
        );
        // Tags stay nested, and nothing between the marks shows.
        for html in ["<p>||one</p>\n<p>two||</p>", "<b>||one</b> two||"] {
            let html = hidden(html).unwrap();
            let rich = super::rich(&html).unwrap();
            let masked = rich.masked_text();
            assert!(!masked.contains("one") && !masked.contains("two"), "{html}");
        }
        assert_eq!(
            hidden("<p>||one</p>\n<p>two||</p>").as_deref(),
            Some(
                "<p><span data-mx-spoiler>one</span></p>\n<p><span data-mx-spoiler>two</span></p>"
            )
        );
    }

    #[test]
    fn unsafe_links_are_text() {
        let rich = rich("<a href=\"javascript:alert(1)\">click</a>").unwrap();
        assert!(rich.blocks[0].spans.is_empty());
    }

    #[test]
    fn bare_links_in_html_are_found() {
        let rich = rich("<p>see https://example.org</p>").unwrap();
        assert_eq!(
            rich.blocks[0].spans[0].style,
            Style::Link("https://example.org".into())
        );
    }
}
