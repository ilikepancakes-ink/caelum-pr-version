// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The HTML of a formatted Matrix message as [`Rich`] text.
//!
//! Only what the Matrix spec suggests clients send is kept: paragraphs,
//! headings, quotes, lists, code, bold, italic, strike-through, colours, links,
//! custom emoji and foldable details. Anything else shows as its text. The reply fallback (`<mx-reply>`) is
//! dropped, as replies show their original separately.

use caelum_core::markup::{Block, BlockKind, Rich, Span, Style};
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
            "a" | "b" | "strong" | "i" | "em" | "del" | "s" | "code" | "br" | "img" | "span"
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
            match self.blocks.last_mut() {
                Some(last)
                    if last.kind == kind
                        && last.depth == self.depth
                        && !matches!(kind, BlockKind::Code | BlockKind::Summary { .. }) =>
                {
                    let shift = last.text.len() + 2;
                    last.text.push_str("\n\n");
                    last.text.push_str(&self.text);
                    last.spans.extend(spans.into_iter().map(|mut s| {
                        s.range = s.range.start + shift..s.range.end + shift;
                        s
                    }));
                }
                _ => self.blocks.push(Block {
                    kind,
                    text: std::mem::take(&mut self.text),
                    spans,
                    depth: self.depth,
                }),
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
            "p" | "div" | "table" | "tr" | "hr" => self.block(None, |b| b.children(node)),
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
            "del" | "s" | "strike" => self.inline(Style::Strike, |b| b.children(node)),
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
                let Some(alt) = attr("alt").or_else(|| attr("title")) else {
                    return;
                };
                // A custom emoji shows as its picture where it can, else as
                // its text.
                match attr("src").filter(|src| src.starts_with("mxc://")) {
                    Some(src) if attr("data-mx-emoticon").is_some() => {
                        self.inline(Style::Emoticon(src), |b| b.push_text(&alt))
                    }
                    _ => self.push_text(&alt),
                }
            }
            _ => self.children(node),
        }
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
    fn nesting_has_an_end() {
        let nested = |tag: &str, levels: usize| [&format!("<{tag}>").repeat(levels), "x"].concat();
        let keeps = |html: &str| rich(html).is_some_and(|rich| rich.words().ends_with('x'));
        for tag in ["div", "ul", "details"] {
            assert!(keeps(&nested(tag, 90)), "{tag}");
            // An event has room for many more, but this many used to be more
            // than the stack has room for.
            assert!(!keeps(&nested(tag, 3000)), "{tag}");
        }
    }

    #[test]
    fn custom_emoji_keep_their_picture_and_text() {
        let rich = rich(
            "Hi <img data-mx-emoticon src=\"mxc://example.org/blob\" alt=\":blob:\" height=\"32\"> \
             <img src=\"mxc://example.org/photo\" alt=\"a photo\">",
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
