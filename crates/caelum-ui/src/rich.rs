// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Message text with its formatting: paragraphs, quotes, code blocks and
//! tables, bold, italic, underlined, struck-through, raised, lowered, colored
//! and code ranges, links that open when clicked, custom emoji, pictures and
//! formulas, and parts that unfold.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use crate::zoom::px;
use caelum_core::markup::{Block, BlockKind, Cell, Formula, Rich, Style, TextPicture};
use gpui::accesskit::{Action, Node, NodeId, Role};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    A11ySubtreeBuilder, AnyElement, App, AvailableSpace, Bounds, ClipboardItem, CursorStyle,
    Element, ElementId, FontStyle, FontWeight, GlobalElementId, HighlightStyle, Hitbox,
    HitboxBehavior, Hsla, InspectorElementId, InteractiveElement as _, IntoElement, LayoutId,
    MouseButton, MouseDownEvent, MouseUpEvent, ParentElement as _, Pixels, Point, RenderOnce,
    ShapedLine, SharedString, StatefulInteractiveElement as _, StrikethroughStyle, Styled as _,
    StyledText, Task, TextAlign, TransformationMatrix, UnderlineStyle, Window, div, point, size,
};

use crate::icons::{Icon, icon};
use crate::images::Picture;
use crate::room::{ROOM_FAMILY, room};
use crate::theme::{EMOTICON_FAMILY, Palette, Type as _, legible};
use crate::widgets::{icon_button_in, target_size};

/// Opens a link's address.
pub type LinkHandler = Rc<dyn Fn(&str, &mut Window, &mut App)>;

/// Shows a message's hidden text.
pub type RevealHandler = Rc<dyn Fn(&mut Window, &mut App)>;

/// Folds the part under the summary at a place among the blocks, or unfolds
/// it.
pub type FoldHandler = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// What clicking in a message's text calls.
#[derive(Clone)]
pub struct Clicks {
    pub link: LinkHandler,
    /// Where there is one, spoilers stay hidden until it is called.
    pub reveal: Option<RevealHandler>,
    pub fold: FoldHandler,
    /// The places it was called for, an odd number of times.
    pub folded: Rc<HashSet<usize>>,
}

/// What clicking part of a text does.
#[derive(Clone)]
enum Target {
    Link(SharedString),
    /// Hidden text: shows it.
    Reveal,
}

/// The loaded pictures of custom emoji and others in the text, by key.
pub type Pictures = HashMap<String, Picture>;

/// How formatted text looks inside a bubble.
#[derive(Clone, Copy)]
pub struct RichColors {
    /// The bubble's text.
    pub text: Hsla,
    pub link: Hsla,
    /// Behind code.
    pub code: Hsla,
    /// Behind it all.
    pub background: Hsla,
}

/// How far a part that unfolds is from its summary's edge, and how many
/// times over for parts inside of parts, so that there stays room for text.
const INDENT: f32 = 18.;
const INDENTS: usize = 5;

/// Selecting text across a message works on desktops; Android has its own
/// way of copying a message.
const SELECTABLE: bool = cfg!(not(target_os = "android"));

/// `rich` as blocks one under another. Custom emoji and pictures show as
/// such where `pictures` has them, else as their text. The blocks are at
/// `order` and after among the texts a selection takes in (see
/// [`selectable_in_order`](crate::widgets::selectable_in_order)).
pub fn render(
    rich: &Rich,
    colors: RichColors,
    mono: SharedString,
    italic: bool,
    mut clicks: Clicks,
    pictures: &Pictures,
    order: u64,
) -> gpui::Div {
    let hidden = clicks
        .reveal
        .is_some()
        .then(|| rich.has_spoilers().then(|| rich.with_hidden_spoilers()))
        .flatten();
    clicks.reveal = clicks.reveal.filter(|_| hidden.is_some());
    let rich = hidden.as_ref().unwrap_or(rich);
    let look = Look {
        colors,
        mono,
        italic,
        clicks,
        pictures,
        order,
    };
    let mut shown = rich
        .unfolded(|ix| look.clicks.folded.contains(&ix))
        .peekable();
    let mut out = Vec::new();
    while let Some((ix, block, open)) = shown.next() {
        let Some(cell) = block.cell else {
            out.push(look.block(ix, block, open));
            continue;
        };
        let mut cells = vec![(cell, ix, block, open)];
        while let Some((ix, block, open)) =
            shown.next_if(|(_, block, _)| block.cell.is_some_and(|next| next.table == cell.table))
        {
            cells.extend(block.cell.map(|cell| (cell, ix, block, open)));
        }
        out.push(look.table(cells));
    }
    div().flex().flex_col().gap_1().min_w_0().children(out)
}

/// What the blocks of a message have in common.
struct Look<'a> {
    colors: RichColors,
    mono: SharedString,
    italic: bool,
    clicks: Clicks,
    pictures: &'a Pictures,
    order: u64,
}

impl Look<'_> {
    /// The block at `ix`, unfolded if it is a summary that is `open`.
    fn block(&self, ix: usize, block: &Block, open: bool) -> AnyElement {
        let Self {
            colors,
            clicks,
            pictures,
            ..
        } = self;
        let colors = *colors;
        let order = self.order + ix as u64;
        let cell = div().min_w_0().cursor_text();
        let cell = match figure(ix, block, colors, clicks, pictures, order) {
            Some(figure) => cell.child(figure),
            None => {
                let text = LinkText::new(
                    ("block", ix),
                    block,
                    colors,
                    self.italic,
                    clicks.clone(),
                    pictures,
                )
                .in_order(order);
                let line = text.line();
                // Around the text alone, to win over the block's own.
                cell.child(
                    div()
                        .min_w_0()
                        .when_some(line, |d, line| d.line_height(gpui::relative(line)))
                        .child(text),
                )
            }
        };
        let cell = match block.kind {
            BlockKind::Paragraph => cell,
            BlockKind::Summary { .. } => {
                return summary(ix, block, open, cell, colors, clicks);
            }
            BlockKind::Heading => cell.t_name().font_weight(FontWeight::BOLD),
            BlockKind::Quote => cell
                .pl_2()
                .border_l_2()
                .border_color(colors.text.opacity(0.45))
                .opacity(0.9),
            BlockKind::Code => {
                let copy = CopyCode {
                    ix,
                    code: block.text.clone().into(),
                    color: colors.text,
                };
                let code = cell
                    .flex_1()
                    .px_2()
                    .py_1()
                    .font_family(self.mono.clone())
                    // layout: the code font is wider than the text's
                    .text_size(px(13.))
                    .line_height(px(19.));
                div()
                    .flex()
                    .items_start()
                    .min_w_0()
                    .rounded(px(6.))
                    .bg(colors.code)
                    .child(code)
                    .child(copy)
            }
        };
        cell.ml(indent(block)).into_any_element()
    }

    /// A table of these blocks, each with its place among all and whether it
    /// is an open summary.
    fn table(&self, blocks: Vec<(Cell, usize, &Block, bool)>) -> AnyElement {
        let first = blocks[0].1;
        // The parts that unfold around the table are not inside its cells.
        let depth = blocks.iter().map(|(_, _, block, _)| block.depth).min();
        let depth = depth.unwrap_or_default();
        let columns = blocks.iter().map(|(cell, ..)| cell.column).max();
        let mut rows: Vec<TableRow> = Vec::new();
        for (cell, ix, block, open) in blocks {
            if rows.last().is_none_or(|row| row.row != cell.row) {
                rows.push(TableRow {
                    row: cell.row,
                    header: true,
                    cells: Vec::new(),
                });
            }
            let row = rows.last_mut().expect("there is one now");
            row.header &= cell.header;
            if row
                .cells
                .last()
                .is_none_or(|last| last.column != cell.column)
            {
                row.cells.push(TableCell {
                    column: cell.column,
                    header: cell.header,
                    blocks: Vec::new(),
                    measured: Vec::new(),
                    text: String::new(),
                });
            }
            let mut inside = block.clone();
            inside.depth -= depth;
            let into = row.cells.last_mut().expect("there is one now");
            into.blocks.push(self.block(ix, &inside, open));
            into.measured.push(self.block(ix, &inside, open));
            into.text.push_str(&inside.text);
            into.text.push('\n');
        }
        let table = Table {
            ix: first,
            columns: columns.unwrap_or_default() + 1,
            rows,
            colors: self.colors,
        };
        div()
            .ml(px(depth.min(INDENTS) as f32 * INDENT))
            .min_w_0()
            .child(table)
            .into_any_element()
    }
}

/// The room around what is in a table's cell, in pixels.
const CELL: (f32, f32) = (8., 4.);

/// A column gets narrower than its longest word only if that is wider than
/// this, in pixels. Where this is still too much, the table scrolls.
const COLUMN: f32 = 120.;

/// Lines of text in columns. GPUI's own grid cannot tell how narrow a text
/// can get, and gives every column the same width where there is not enough
/// for all.
#[derive(IntoElement)]
struct Table {
    /// The place of its first block.
    ix: usize,
    columns: usize,
    rows: Vec<TableRow>,
    colors: RichColors,
}

struct TableRow {
    row: usize,
    /// All of it names the columns.
    header: bool,
    cells: Vec<TableCell>,
}

struct TableCell {
    column: usize,
    header: bool,
    blocks: Vec<AnyElement>,
    /// The same ones, to find how wide they are.
    measured: Vec<AnyElement>,
    text: String,
}

impl RenderOnce for Table {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let line = self.colors.text.opacity(0.25);
        let padding = f32::from(px(CELL.0)) * 2.;
        // How wide each column would be, and how narrow it can get.
        let mut widths = vec![(padding, padding); self.columns];
        let mut rows = self.rows;
        for cell in rows.iter_mut().flat_map(|row| &mut row.cells) {
            let weight = cell.header.then_some(FontWeight::BOLD);
            let (mut wide, narrow) = with_weight(weight, window, |window| {
                let mut wide = 0f32;
                for block in &mut cell.measured {
                    let space = size(AvailableSpace::MaxContent, AvailableSpace::MaxContent);
                    wide = wide.max(block.layout_as_root(space, window, cx).width.into());
                }
                (wide, longest_word(&cell.text, window))
            });
            // Rounding must not break a line that has the room it takes.
            wide = wide.ceil() + 2. + padding;
            let narrow = (narrow.ceil() + 2.).min(px(COLUMN).into()) + padding;
            let column = &mut widths[cell.column];
            column.0 = column.0.max(wide);
            column.1 = column.1.max(narrow.min(wide));
        }
        let sum = |part: fn(&(f32, f32)) -> f32| widths.iter().map(part).sum::<f32>();
        let (wide, narrow) = (sum(|(wide, _)| *wide), sum(|(_, narrow)| *narrow));
        let last_row = rows.len() - 1;
        let rows = rows.into_iter().enumerate().map(|(ix, row)| {
            let mut cells = row.cells.into_iter().peekable();
            let cells = widths.iter().enumerate().map(|(column, (wide, narrow))| {
                let cell = cells.next_if(|cell| cell.column == column);
                let header = cell.as_ref().is_some_and(|cell| cell.header);
                let role = match header {
                    true => Role::ColumnHeader,
                    false => Role::Cell,
                };
                // All rows shrink the same columns by the same. Wide ones
                // give way long before those that hardly need to.
                let spare = wide - narrow;
                div()
                    .id(("cell", column))
                    .role(role)
                    .flex_basis(gpui::px(*wide))
                    .flex_grow_0()
                    .flex_shrink(1000. * spare.powi(3) / wide)
                    .min_w(gpui::px(*narrow))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .px(px(CELL.0))
                    .py(px(CELL.1))
                    .when(column > 0, |d| d.border_l_1().border_color(line))
                    .when(header, |d| d.font_weight(FontWeight::BOLD))
                    .children(cell.into_iter().flat_map(|cell| cell.blocks))
            });
            div()
                .id(("row", ix))
                .role(Role::Row)
                .flex()
                .debug_selector(move || format!("table-row-{ix}"))
                .when(ix < last_row, |d| d.border_b_1().border_color(line))
                .when(row.header, |d| d.bg(self.colors.code))
                .children(cells.collect::<Vec<_>>())
        });
        let ix = self.ix;
        div()
            .id(("table", ix))
            .role(Role::Table)
            .debug_selector(move || format!("table-{ix}"))
            .flex()
            .max_w_full()
            .rounded(px(6.))
            .border_1()
            .border_color(line)
            .overflow_x_scroll()
            // Scrolling over it up and down goes to the conversation.
            .restrict_scroll_to_axis()
            .child(
                div()
                    .flex_basis(gpui::px(wide))
                    .flex_shrink_1()
                    .min_w(gpui::px(narrow))
                    .children(rows),
            )
    }
}

/// Runs `inside` with text of `weight`.
fn with_weight<R>(
    weight: Option<FontWeight>,
    window: &mut Window,
    inside: impl FnOnce(&mut Window) -> R,
) -> R {
    let style = weight.map(|weight| gpui::TextStyleRefinement {
        font_weight: Some(weight),
        ..Default::default()
    });
    window.with_text_style(style, inside)
}

/// How wide the longest word of `text` is, in the text style of now.
fn longest_word(text: &str, window: &Window) -> f32 {
    let style = window.text_style();
    let font_size = style.font_size.to_pixels(window.rem_size());
    // The one with the most letters is wide enough a guess.
    let word = text
        .split_whitespace()
        .max_by_key(|word| word.chars().count());
    let Some(word) = word else {
        return 0.;
    };
    let run = style.to_run(word.len());
    let text = SharedString::from(word.to_owned());
    let line = window
        .text_system()
        .shape_line(text, font_size, &[run], None);
    line.width().into()
}

/// How large the button that copies a code block shows: the block with one
/// line of code is no taller for it.
const COPY: f32 = 27.;

/// How long that button says that the code was copied.
const COPIED: Duration = Duration::from_secs(2);

/// The button beside a code block that copies all of it.
#[derive(IntoElement)]
struct CopyCode {
    ix: usize,
    code: SharedString,
    color: Hsla,
}

impl RenderOnce for CopyCode {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self { ix, code, color } = self;
        // The time until the button is itself again.
        let copied = window.use_keyed_state(("copied-code", ix), cx, |_, _| None::<Task<()>>);
        let (sign, label) = if copied.read(cx).is_some() {
            (Icon::Check, "Copied")
        } else {
            (Icon::Copy, "Copy code")
        };
        let palette = Palette::get(cx);
        icon_button_in(
            ("copy-code", ix),
            sign,
            14.,
            color.opacity(0.7),
            label,
            &palette,
            move |_, _, cx| {
                // The message around the code must not also open its actions.
                cx.stop_propagation();
                cx.write_to_clipboard(ClipboardItem::new_string(code.to_string()));
                copied.update(cx, |copied, cx| {
                    *copied = Some(cx.spawn(async move |copied, cx| {
                        cx.background_executor().timer(COPIED).await;
                        let _ = copied.update(cx, |copied, cx| {
                            *copied = None;
                            cx.notify();
                        });
                    }));
                    cx.notify();
                });
            },
        )
        .w(target_size(COPY))
        .tap_height(COPY)
        .debug_selector(move || format!("copy-code-{ix}"))
    }
}

fn indent(block: &Block) -> Pixels {
    px(block.depth.min(INDENTS) as f32 * INDENT)
}

/// The line that unfolds what is under it, with `text` as its words.
fn summary(
    ix: usize,
    block: &Block,
    open: bool,
    text: gpui::Div,
    colors: RichColors,
    clicks: &Clicks,
) -> AnyElement {
    let fold = clicks.fold.clone();
    let sign = if open {
        Icon::ChevronDown
    } else {
        Icon::ChevronRight
    };
    div()
        .id(("fold", ix))
        .role(Role::DisclosureTriangle)
        .aria_label(block.text.clone())
        .aria_expanded(open)
        .debug_selector(|| format!("fold-{ix}"))
        .ml(indent(block))
        .flex()
        .items_start()
        .cursor_pointer()
        .on_click(move |_, window, cx| {
            // The bubble around the text must not also open its actions.
            cx.stop_propagation();
            if !gpui_base::TextSelection::has_selection(window, cx) {
                fold(ix, window, cx);
            }
        })
        .child(
            div()
                .flex_none()
                .w(px(INDENT))
                .h(px(20.))
                .flex()
                .items_center()
                .child(icon(sign, 14., colors.text)),
        )
        .child(text.cursor_pointer().font_weight(FontWeight::MEDIUM))
        .into_any_element()
}

/// The custom emoji of `block` to show as pictures: those whose picture has
/// come and whose text is a `:shortcode:` that the emoticon font makes room
/// for. The others stay words.
fn emoticons(block: &Block, pictures: &Pictures) -> Vec<(Range<usize>, Picture)> {
    if block.kind == BlockKind::Code {
        return Vec::new();
    }
    let mut found: Vec<_> = block
        .spans
        .iter()
        .filter_map(|span| {
            let Style::Emoticon(key) = &span.style else {
                return None;
            };
            let name = block
                .text
                .get(span.range.clone())?
                .strip_prefix(':')?
                .strip_suffix(':')?;
            if name.is_empty() || !name.bytes().all(|b| b.is_ascii_graphic() && b != b':') {
                return None;
            }
            Some((span.range.clone(), pictures.get(key)?.clone()))
        })
        .collect();
    found.sort_by_key(|(range, _)| range.start);
    found.dedup_by(|later, kept| later.0.start < kept.0.end);
    found
}

/// The line that text of message size is on, in ems.
const LINE: f32 = 20. / 14.;

/// How much farther the text's font reaches above the line it stands on than
/// below it, in ems (Inter's).
const RISE: f32 = (1984. - 494.) / 2048.;

/// The largest a picture in the text shows, in pixels.
const PICTURE: (f32, f32) = (320., 240.);

/// What shows among words in place of the text that stands for it.
struct Inset {
    range: Range<usize>,
    shows: Shows,
    /// How wide the room for it is, in ems.
    room: f32,
}

enum Shows {
    Emoticon(Picture),
    /// A picture of this size, in pixels.
    Picture(Picture, (f32, f32)),
    /// A formula in this color.
    Formula(Arc<Formula>, Hsla),
    /// Smaller text, raised by so many ems, or lowered where that is less
    /// than none.
    Script(Box<ShapedLine>, f32),
}

impl Shows {
    /// How tall the line has to be for it, in ems.
    fn line(&self) -> f32 {
        match self {
            Shows::Emoticon(_) => LINE,
            Shows::Picture(_, (_, height)) => (height + 2.) / 14.,
            // As much above the middle of the line as below it.
            Shows::Formula(formula, _) => {
                let ems = |thousandths: i32| thousandths as f32 / 1000.;
                let (above, below) = (ems(formula.height), ems(formula.depth));
                (2. * above - RISE).max(2. * below + RISE)
            }
            // It fits.
            Shows::Script(..) => LINE,
        }
    }
}

/// How large `picture` shows: as its sender would have it, else as it is,
/// at most `most`.
fn shown_size(wanted: &TextPicture, picture: &Picture, most: (f32, f32)) -> Option<(f32, f32)> {
    let (own_width, own_height) = picture.size()?;
    let aspect = own_width / own_height;
    let (width, height) = match (wanted.width, wanted.height) {
        // Its shape stays, as in browsers it would not.
        (_, Some(height)) => (height as f32 * aspect, height as f32),
        (Some(width), None) => (width as f32, width as f32 / aspect),
        (None, None) => (own_width, own_height),
    };
    let scale = (most.0 / width).min(most.1 / height).min(1.);
    Some((width * scale, height * scale))
}

/// How large raised and lowered text is, how far it is raised and how far
/// lowered, in ems.
const SCRIPT: f32 = 0.75;
const RAISED: f32 = 0.38;
const LOWERED: f32 = 0.18;

/// The words of `block` that are raised or lowered, and by how much, in ems.
/// Each goes on one line, so that a line can break between them.
fn scripts(block: &Block) -> Vec<(Range<usize>, f32)> {
    let mut found: Vec<(Range<usize>, f32)> = Vec::new();
    if block.kind == BlockKind::Code {
        return found;
    }
    for span in &block.spans {
        let rise = match span.style {
            Style::Superscript => RAISED,
            Style::Subscript => -LOWERED,
            _ => continue,
        };
        let Some(text) = block.text.get(span.range.clone()) else {
            continue;
        };
        for word in text.split_whitespace() {
            let start = span.range.start + (word.as_ptr() as usize - text.as_ptr() as usize);
            found.push((start..start + word.len(), rise));
        }
    }
    // Of those inside each other, the outer one.
    found.sort_by_key(|(range, _)| (range.start, Reverse(range.end)));
    found.dedup_by(|later, kept| later.0.start < kept.0.end);
    found
}

/// What shows among the words of `block`, and the text to lay out, which
/// makes room for it where that takes more than a font.
fn insets(block: &Block, colors: RichColors, pictures: &Pictures) -> (Vec<Inset>, String) {
    let mut laid_out = block.text.clone();
    let mut found: Vec<_> = emoticons(block, pictures)
        .into_iter()
        .map(|(range, picture)| Inset {
            range,
            shows: Shows::Emoticon(picture),
            room: 2. * 0.7,
        })
        .collect();
    if block.kind == BlockKind::Code {
        return (found, laid_out);
    }
    for span in &block.spans {
        let Some(text) = block.text.get(span.range.clone()) else {
            continue;
        };
        let (shows, wide) = match &span.style {
            Style::Math(formula) => (
                Shows::Formula(formula.clone(), colors.text),
                formula.width as f32 / 1000.,
            ),
            Style::Picture(wanted) => {
                let Some(picture) = pictures.get(&wanted.key) else {
                    continue;
                };
                let most = (Formula::WIDEST_AMONG_WORDS as f32 / 1000. * 14., 32.);
                let Some(size) = shown_size(wanted, picture, most) else {
                    continue;
                };
                (Shows::Picture(picture.clone(), size), size.0 / 14.)
            }
            _ => continue,
        };
        let Some((filler, room)) = room(text, wide) else {
            continue;
        };
        let apart = |other: &Inset| {
            other.range.end <= span.range.start || span.range.end <= other.range.start
        };
        if found.iter().all(apart) {
            laid_out.replace_range(span.range.clone(), &filler);
            found.push(Inset {
                range: span.range.clone(),
                shows,
                room,
            });
        }
    }
    found.sort_by_key(|inset| inset.range.start);
    (found, laid_out)
}

/// Draws `formula` as large as `bounds`.
fn paint_formula(
    formula: &Formula,
    bounds: Bounds<Pixels>,
    color: Hsla,
    window: &mut Window,
    cx: &App,
) {
    // The name its drawing is kept by.
    let name = format!("formula {} {}", formula.own_line, formula.tex);
    if let Err(error) = window.paint_svg(
        bounds,
        name.into(),
        Some(formula.svg.as_bytes()),
        TransformationMatrix::unit(),
        color,
        cx,
    ) {
        log::warn!("cannot draw a formula: {error:#}");
    }
}

/// The formula or picture that is all of a block, if it can show.
fn figure(
    ix: usize,
    block: &Block,
    colors: RichColors,
    clicks: &Clicks,
    pictures: &Pictures,
    order: u64,
) -> Option<AnyElement> {
    let (shows, (width, height)) = match block.figure()? {
        Style::Math(formula) => {
            let (_, style) = highlights(block, colors, false).into_iter().next()?;
            let formula = formula.clone();
            let size = |thousandths: f32| thousandths / 1000. * 14.;
            let (width, height) = (
                size(formula.width as f32),
                size((formula.height + formula.depth) as f32),
            );
            let color = style.color.unwrap_or(colors.text);
            let drawing = gpui::canvas(
                |_, _, _| {},
                move |bounds, _, window, cx| paint_formula(&formula, bounds, color, window, cx),
            );
            (drawing.size_full().into_any_element(), (width, height))
        }
        Style::Picture(wanted) => {
            let picture = pictures.get(&wanted.key)?;
            let (width, height) = shown_size(wanted, picture, PICTURE)?;
            let picture = picture.clone().contain(width, height).max_w_full();
            (picture.rounded(px(6.)).into_any_element(), (width, height))
        }
        _ => return None,
    };
    if !(width > 0. && height > 0.) {
        return None;
    }
    // Narrower than its place, or as wide as that and as much less tall.
    let shows = div()
        .w(px(width))
        .max_w_full()
        .aspect_ratio(width / height)
        .child(shows);
    let link = block.spans.iter().find_map(|span| match &span.style {
        Style::Link(url) if span.range == (0..block.text.len()) => Some(url.clone()),
        _ => None,
    });
    let shows = match link {
        Some(url) => {
            let clicks = clicks.clone();
            shows
                .id(("figure-link", ix))
                .role(Role::Link)
                .aria_label(block.text.clone())
                .cursor_pointer()
                .on_click(move |_, window, cx| {
                    // The bubble around it must not also open its actions.
                    cx.stop_propagation();
                    if !gpui_base::TextSelection::has_selection(window, cx) {
                        (clicks.link)(&url, window, cx);
                    }
                })
                .into_any_element()
        }
        None => shows.into_any_element(),
    };
    let figure = Figure {
        id: ("figure", ix).into(),
        text: block.text.clone().into(),
        shows,
        order,
    };
    Some(figure.into_any_element())
}

/// A formula or picture on a line of its own, which a selection takes in
/// whole, as the text that stands for it.
struct Figure {
    id: ElementId,
    text: SharedString,
    shows: AnyElement,
    order: u64,
}

impl Element for Figure {
    type RequestLayoutState = Option<gpui_base::TextSelectionHandle>;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn a11y_role(&self) -> Option<Role> {
        Some(Role::Image)
    }

    fn write_a11y_info(&self, node: &mut Node) {
        node.set_label(self.text.to_string());
    }

    fn request_layout(
        &mut self,
        global_id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let state = text_state(
            global_id.expect("a figure has an id"),
            &self.text,
            window,
            cx,
        );
        (self.shows.request_layout(window, cx), state.selection)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        selection: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.shows.prepaint(window, cx);
        if let Some(handle) = selection {
            let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
            register(handle, hitbox, bounds, self.order, window, cx);
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        selection: &mut Self::RequestLayoutState,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.shows.paint(window, cx);
        let selected = selection.as_ref().and_then(|handle| handle.snapshot(cx));
        if selected.is_some() {
            let color = gpui_base::Theme::global(cx).tokens.colors.selection;
            window.paint_quad(gpui::fill(bounds, color));
        }
    }
}

/// One block's text, styled, selectable on desktops, with clickable links,
/// and custom emoji, pictures and formulas among its words.
///
/// GPUI lays out text of one size without pictures in it, so a custom emoji keeps its
/// `:shortcode:` as text, drawn in a font of nothing that makes room for the
/// picture, and the picture is painted there. So it is with the others, with
/// [`room`] made to measure, and with raised and lowered words. Selecting and copying one gives the shortcode, as
/// in other clients, the picture's description or the formula's TeX.
pub struct LinkText {
    id: ElementId,
    text: SharedString,
    /// The text to lay out, how it looks, and which parts of it are in
    /// another font.
    laid_out: String,
    highlights: Vec<(Range<usize>, HighlightStyle)>,
    fonts: Vec<(Range<usize>, SharedString)>,
    /// The words to show raised or lowered. How wide they are is only known
    /// once the text is laid out: then they are among the insets.
    scripts: Vec<(Range<usize>, f32)>,
    /// All of that, from then on.
    styled: StyledText,
    links: Vec<(Range<usize>, Target)>,
    insets: Vec<Inset>,
    clicks: Clicks,
    order: u64,
}

impl LinkText {
    fn new(
        id: impl Into<ElementId>,
        block: &Block,
        colors: RichColors,
        italic: bool,
        clicks: Clicks,
        pictures: &Pictures,
    ) -> Self {
        let text: SharedString = block.text.clone().into();
        let (mut insets, laid_out) = insets(block, colors, pictures);
        let mut highlights = highlights(block, colors, clicks.reveal.is_some());
        if italic {
            if highlights.is_empty() {
                highlights.push((0..text.len(), HighlightStyle::default()));
            }
            for (_, style) in &mut highlights {
                style.font_style = Some(FontStyle::Italic);
            }
        }
        // The edges of its span make each of them pieces of its own, so its
        // color and font take in nothing else.
        for (range, style) in &mut highlights {
            let inset = insets
                .iter_mut()
                .find(|inset| inset.range.start <= range.start && range.end <= inset.range.end);
            if let Some(inset) = inset {
                let color = style.color.replace(gpui::transparent_black());
                if let (Shows::Formula(_, ink), Some(color)) = (&mut inset.shows, color) {
                    *ink = color;
                }
            }
        }
        let family = |inset: &Inset| match inset.shows {
            Shows::Emoticon(_) => EMOTICON_FAMILY,
            Shows::Picture(..) | Shows::Formula(..) | Shows::Script(..) => ROOM_FAMILY,
        };
        let fonts: Vec<_> = insets
            .iter()
            .map(|inset| (inset.range.clone(), family(inset).into()))
            .collect();
        let mut scripts = scripts(block);
        let taken = |range: &Range<usize>| {
            let mut insets = insets.iter().map(|inset| &inset.range);
            insets.any(|other| other.start < range.end && range.start < other.end)
        };
        scripts.retain(|(range, _)| !taken(range));
        let links = block
            .spans
            .iter()
            .filter_map(|s| match &s.style {
                Style::Link(url) => Some((s.range.clone(), Target::Link(url.clone().into()))),
                Style::Spoiler if clicks.reveal.is_some() => {
                    Some((s.range.clone(), Target::Reveal))
                }
                _ => None,
            })
            .collect();
        Self {
            id: id.into(),
            styled: StyledText::new(text.clone()),
            laid_out,
            highlights,
            fonts,
            scripts,
            text,
            links,
            insets,
            clicks,
            order: 0,
        }
    }

    /// How tall its lines have to be, in ems, where that is more than usual.
    fn line(&self) -> Option<f32> {
        let lines = self.insets.iter().map(|inset| inset.shows.line());
        lines.reduce(f32::max).filter(|line| *line > LINE)
    }

    /// Makes room for the raised and lowered words, which show smaller than
    /// the others. One without ASCII, which takes some to make room, stays as
    /// it is.
    fn shrink_scripts(&mut self, window: &Window) {
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        for (range, rise) in std::mem::take(&mut self.scripts) {
            let mut runs = Vec::new();
            let mut at = range.start;
            // The edges of its span and of those inside it are among these.
            let over = self.highlights.iter_mut();
            for (piece, look) in over.filter(|(piece, _)| piece.start < range.end) {
                let (start, end) = (piece.start.max(range.start), piece.end.min(range.end));
                if start >= end {
                    continue;
                }
                if at < start {
                    runs.push(style.to_run(start - at));
                }
                let mut look = *look;
                // The line it is on has that already.
                look.background_color = None;
                runs.push(style.clone().highlight(look).to_run(end - start));
                at = end;
            }
            if at < range.end {
                runs.push(style.to_run(range.end - at));
            }
            let text = SharedString::from(self.text[range.clone()].to_owned());
            let system = window.text_system();
            let line = system.shape_line(text, font_size * SCRIPT, &runs, None);
            let wide = line.width() / font_size;
            let Some((filler, wide)) = room(&self.text[range.clone()], wide) else {
                continue;
            };
            self.laid_out.replace_range(range.clone(), &filler);
            self.fonts.push((range.clone(), ROOM_FAMILY.into()));
            self.insets.push(Inset {
                range,
                shows: Shows::Script(Box::new(line), rise),
                room: wide,
            });
        }
        // Only what is raised or lowered shows its lines and colors.
        let rooms = self.insets.iter().filter_map(|inset| match inset.shows {
            Shows::Script(..) => Some(inset.range.clone()),
            _ => None,
        });
        let clear = HighlightStyle {
            color: Some(gpui::transparent_black()),
            ..HighlightStyle::default()
        };
        let rooms: Vec<_> = rooms.collect();
        for room in rooms {
            self.highlights = std::mem::take(&mut self.highlights)
                .into_iter()
                .flat_map(|(piece, look)| {
                    let inside = piece.start.max(room.start)..piece.end.min(room.end);
                    if inside.is_empty() {
                        return vec![(piece, look)];
                    }
                    let hidden = HighlightStyle {
                        background_color: look.background_color,
                        ..clear
                    };
                    let around = [
                        (piece.start..inside.start, look),
                        (inside.clone(), hidden),
                        (inside.end..piece.end, look),
                    ];
                    let kept = around.into_iter().filter(|(range, _)| !range.is_empty());
                    kept.collect()
                })
                .collect();
        }
        self.fonts.sort_by_key(|(range, _)| range.start);
    }

    /// Sets where the text is among the texts a selection takes in.
    fn in_order(mut self, order: u64) -> Self {
        self.order = order;
        self
    }
}

/// The spans of `block` as highlights that do not overlap, as
/// [`StyledText`] needs: each piece between two span edges gets the styles
/// of every span over it. Hidden spoilers are bars of the text's color.
fn highlights(
    block: &Block,
    colors: RichColors,
    hidden: bool,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let mut edges: Vec<usize> = block
        .spans
        .iter()
        .flat_map(|s| [s.range.start, s.range.end])
        .filter(|&i| i <= block.text.len() && block.text.is_char_boundary(i))
        .collect();
    edges.sort_unstable();
    edges.dedup();
    // Outer spans before those inside them, whose colors count more. A block
    // has them the other way round.
    let mut spans: Vec<_> = block.spans.iter().rev().collect();
    spans.sort_by_key(|s| (s.range.start, Reverse(s.range.end)));
    let mut spans = spans.into_iter().peekable();
    // Those over the piece.
    let mut over = Vec::new();
    let mut out = Vec::new();
    for pair in edges.windows(2) {
        let (start, end) = (pair[0], pair[1]);
        while let Some(span) = spans.next_if(|s| s.range.start <= start) {
            over.push(span);
        }
        over.retain(|s| end <= s.range.end);
        if !over.is_empty() {
            let styles = over.iter().map(|s| &s.style);
            out.push((start..end, highlight(styles, colors, hidden)));
        }
    }
    out
}

/// How text looks with all of `styles`, outer ones first.
fn highlight<'a>(
    styles: impl Iterator<Item = &'a Style>,
    colors: RichColors,
    hidden: bool,
) -> HighlightStyle {
    let mut style = HighlightStyle::default();
    let (mut strike, mut under, mut link, mut secret) = (false, false, false, false);
    // What the sender chose. It must not make text that cannot be read.
    let (mut color, mut on) = (None, None);
    for one in styles {
        match one {
            Style::Bold => style.font_weight = Some(FontWeight::BOLD),
            Style::Italic => style.font_style = Some(FontStyle::Italic),
            Style::Strike => strike = true,
            Style::Code => (style.background_color, on) = (Some(colors.code), None),
            Style::Spoiler if hidden => secret = true,
            Style::Spoiler => (style.background_color, on) = (Some(colors.code), None),
            Style::Underline => under = true,
            // See `LinkText`.
            Style::Emoticon(_)
            | Style::Math(_)
            | Style::Picture(_)
            | Style::Superscript
            | Style::Subscript => {}
            // It looks like a link whatever its sender would rather have.
            Style::Link(_) => link = true,
            Style::Color(value) => color = Some(Hsla::from(gpui::rgb(*value))),
            Style::Background(value) => {
                on = Some(Hsla::from(gpui::rgb(*value)));
                style.background_color = on;
            }
        }
    }
    if secret {
        style.color = Some(gpui::transparent_black());
        style.background_color = Some(colors.text.opacity(0.7));
    } else if let Some(on) = on {
        let ink = if link { Some(colors.link) } else { color };
        style.color = Some(legible(ink.unwrap_or(colors.text), on));
    } else if link {
        style.color = Some(colors.link);
    } else {
        style.color = color.map(|color| legible(color, colors.background));
    }
    let line = style.color.unwrap_or(colors.text);
    style.strikethrough = strike.then_some(StrikethroughStyle {
        thickness: px(1.),
        color: Some(line),
    });
    style.underline = (under || link).then_some(UnderlineStyle {
        thickness: px(1.),
        color: Some(line),
        wavy: false,
    });
    style
}

/// What a block keeps between frames.
#[derive(Clone)]
pub struct TextState {
    selection: Option<gpui_base::TextSelectionHandle>,
    /// The link a press began on, to open when it ends on it too.
    pressed: Rc<std::cell::Cell<Option<usize>>>,
}

struct Retained {
    state: TextState,
    _refresh: Option<gpui::Subscription>,
}

/// What the text of the element `id` keeps, with `text` as what copying it
/// gives.
fn text_state(
    id: &GlobalElementId,
    text: &SharedString,
    window: &mut Window,
    cx: &mut App,
) -> TextState {
    let state = window.with_element_state(id, |retained: Option<Retained>, window| {
        let retained = retained.unwrap_or_else(|| {
            let (selection, refresh) = if SELECTABLE {
                let handle = gpui_base::TextSelectionHandle::new(text.clone(), cx);
                // A drag changes the selection without a frame of its own.
                let refresh = handle.refresh_window_on_change(window, cx);
                (Some(handle), Some(refresh))
            } else {
                (None, None)
            };
            Retained {
                state: TextState {
                    selection,
                    pressed: Rc::default(),
                },
                _refresh: refresh,
            }
        });
        (retained.state.clone(), retained)
    });
    if let Some(handle) = &state.selection {
        handle.set_fallback_copy_text(text.to_string(), cx);
    }
    state
}

/// Lets a selection take in the text of `handle`, at `order` among the
/// texts, for this frame.
fn register(
    handle: &gpui_base::TextSelectionHandle,
    hitbox: Hitbox,
    bounds: Bounds<Pixels>,
    order: u64,
    window: &mut Window,
    cx: &mut App,
) {
    let registration = gpui_base::TextSelectionRegistration::new(hitbox, bounds)
        .with_document_order(order)
        .with_text_bounds(vec![bounds])
        .with_rendered_element(handle, window, cx);
    handle.register(registration, window, cx);
}

pub struct LinkPrepaint {
    links: Vec<(Hitbox, usize)>,
    pictures: Vec<AnyElement>,
    /// Which of the insets are formulas, and where they are.
    formulas: Vec<(usize, Bounds<Pixels>)>,
    /// Which of them are raised or lowered words, and where their lines are.
    scripts: Vec<(usize, Point<Pixels>)>,
    /// The links as a screen reader has them.
    aloud: Vec<(NodeId, usize)>,
}

/// Does what clicking a part of a text does.
fn follow(target: &Target, clicks: &Clicks, window: &mut Window, cx: &mut App) {
    match (target, &clicks.reveal) {
        (Target::Link(url), _) => (clicks.link)(url, window, cx),
        (Target::Reveal, Some(reveal)) => reveal(window, cx),
        (Target::Reveal, None) => {}
    }
}

impl Element for LinkText {
    type RequestLayoutState = TextState;
    type PrepaintState = LinkPrepaint;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn a11y_role(&self) -> Option<Role> {
        Some(Role::Label)
    }

    fn write_a11y_info(&self, node: &mut Node) {
        node.set_value(self.text.to_string());
    }

    /// The links are among the text, so they are elements of their own only
    /// here.
    fn a11y_synthetic_children(
        &mut self,
        prepaint: &mut Self::PrepaintState,
        text: &mut A11ySubtreeBuilder,
    ) {
        for (ix, (range, target)) in self.links.iter().enumerate() {
            let mut node = match target {
                Target::Link(url) => {
                    let mut node = Node::new(Role::Link);
                    node.set_label(self.text.get(range.clone()).unwrap_or(url).to_owned());
                    node.set_url(url.to_string());
                    node
                }
                Target::Reveal => {
                    let mut node = Node::new(Role::Button);
                    node.set_label("Show the hidden text");
                    node
                }
            };
            node.add_action(Action::Click);
            let id = text.synthetic_node_id(ix);
            if text.push_child(id, node) {
                prepaint.aloud.push((id, ix));
            }
        }
    }

    fn request_layout(
        &mut self,
        global_id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let state = text_state(
            global_id.expect("LinkText has an id"),
            &self.text,
            window,
            cx,
        );
        self.shrink_scripts(window);
        self.styled = StyledText::new(std::mem::take(&mut self.laid_out))
            .with_highlights(std::mem::take(&mut self.highlights))
            .with_font_family_overrides(std::mem::take(&mut self.fonts));
        let (layout_id, ()) = self
            .styled
            .request_layout(global_id, inspector_id, window, cx);
        (layout_id, state)
    }

    fn prepaint(
        &mut self,
        global_id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.styled
            .prepaint(global_id, inspector_id, bounds, &mut (), window, cx);
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        if let Some(handle) = &state.selection {
            register(handle, hitbox, bounds, self.order, window, cx);
        }
        let layout = self.styled.layout().clone();
        let mut links = Vec::new();
        for (ix, (range, _)) in self.links.iter().enumerate() {
            let (Some(start), Some(end)) = (
                layout.position_for_index(range.start),
                layout.position_for_index(range.end),
            ) else {
                continue;
            };
            for rect in line_rects(start, end, layout.bounds(), layout.line_height()) {
                links.push((window.insert_hitbox(rect, HitboxBehavior::Normal), ix));
            }
        }
        let line_height = layout.line_height();
        let mut pictures = Vec::new();
        let mut formulas = Vec::new();
        let mut scripts = Vec::new();
        for (ix, inset) in self.insets.iter().enumerate() {
            // Where a line begins with it, its start is taken to be at the
            // end of the line before.
            let (Some(end), Some(line)) = (
                layout.position_for_index(inset.range.end),
                layout.line_layout_for_index(inset.range.end),
            ) else {
                continue;
            };
            let line = &line.unwrapped_layout;
            let em = line.font_size;
            let room = em * inset.room;
            let left = end.x - room;
            // As GPUI places the text itself.
            let stands = (line_height - line.ascent - line.descent) / 2. + line.ascent;
            let (width, height) = match &inset.shows {
                Shows::Emoticon(_) => {
                    let side = room.min(line_height);
                    (side, side)
                }
                Shows::Picture(_, (width, height)) => (em * (width / 14.), em * (height / 14.)),
                Shows::Formula(formula, _) => {
                    let ems = |thousandths: f32| em * (thousandths / 1000.);
                    let (above, below) = (ems(formula.height as f32), ems(formula.depth as f32));
                    let bounds = Bounds::new(
                        point(left, end.y + stands - above),
                        size(ems(formula.width as f32), above + below),
                    );
                    formulas.push((ix, bounds));
                    continue;
                }
                Shows::Script(small, rise) => {
                    let own = (line_height - small.ascent - small.descent) / 2. + small.ascent;
                    let top = end.y + stands - em * *rise - own;
                    scripts.push((ix, point(left, top)));
                    continue;
                }
            };
            let (Shows::Emoticon(picture) | Shows::Picture(picture, _)) = &inset.shows else {
                continue;
            };
            if width <= Pixels::ZERO || height <= Pixels::ZERO {
                continue;
            }
            let origin = point(
                left + (room - width) / 2.,
                end.y + (line_height - height) / 2.,
            );
            let zoomed = |side: Pixels| f32::from(side) / crate::zoom::factor();
            let mut element = picture
                .clone()
                .contain(zoomed(width), zoomed(height))
                .debug_selector(|| format!("inset-{ix}"))
                .into_any_element();
            let space = size(
                AvailableSpace::Definite(width),
                AvailableSpace::Definite(height),
            );
            element.prepaint_as_root(origin, space, window, cx);
            pictures.push(element);
        }
        LinkPrepaint {
            links,
            pictures,
            formulas,
            scripts,
            aloud: Vec::new(),
        }
    }

    fn paint(
        &mut self,
        global_id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let layout = self.styled.layout().clone();
        if let Some(handle) = &state.selection {
            let projection = handle.update_runs(
                &[gpui_base::TextSelectionRun::new(
                    self.text.clone(),
                    layout.clone(),
                    bounds,
                )],
                cx,
            );
            let color = gpui_base::Theme::global(cx).tokens.colors.selection;
            for range in projection.ranges().iter().flatten().cloned() {
                if let (Some(start), Some(end)) = (
                    layout.position_for_index(range.start),
                    layout.position_for_index(range.end),
                ) {
                    for rect in line_rects(start, end, layout.bounds(), layout.line_height()) {
                        window.paint_quad(gpui::fill(rect, color));
                    }
                }
            }
        }
        self.styled.paint(
            global_id,
            inspector_id,
            bounds,
            &mut (),
            &mut (),
            window,
            cx,
        );
        for picture in &mut prepaint.pictures {
            picture.paint(window, cx);
        }
        for (ix, bounds) in &prepaint.formulas {
            if let Shows::Formula(formula, color) = &self.insets[*ix].shows {
                paint_formula(formula, *bounds, *color, window, cx);
            }
        }
        for (ix, origin) in &prepaint.scripts {
            let line_height = layout.line_height();
            if let Shows::Script(line, _) = &self.insets[*ix].shows
                && let Err(error) =
                    line.paint(*origin, line_height, TextAlign::Left, None, window, cx)
            {
                log::warn!("cannot draw raised or lowered text: {error:#}");
            }
        }

        for (node, ix) in prepaint.aloud.drain(..) {
            let (target, clicks) = (self.links[ix].1.clone(), self.clicks.clone());
            window.on_a11y_action(node, Action::Click, move |_, window, cx| {
                follow(&target, &clicks, window, cx)
            });
        }
        if prepaint.links.is_empty() {
            return;
        }
        for (hitbox, _) in &prepaint.links {
            window.set_cursor_style(CursorStyle::PointingHand, hitbox);
        }
        let hovered = {
            let links = prepaint.links.clone();
            move |window: &Window| {
                links
                    .iter()
                    .find(|(hitbox, _)| hitbox.is_hovered(window))
                    .map(|(_, ix)| *ix)
            }
        };
        let pressed = state.pressed.clone();
        window.on_mouse_event({
            let hovered = hovered.clone();
            move |event: &MouseDownEvent, phase, window, _| {
                if phase.bubble() && event.button == MouseButton::Left {
                    pressed.set(hovered(window));
                }
            }
        });
        let pressed = state.pressed.clone();
        let links: Vec<Target> = self.links.iter().map(|(_, to)| to.clone()).collect();
        let clicks = self.clicks.clone();
        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
            if !phase.bubble() || event.button != MouseButton::Left {
                return;
            }
            let Some(ix) = pressed.take() else {
                return;
            };
            if hovered(window) == Some(ix) && !gpui_base::TextSelection::has_selection(window, cx) {
                // The bubble around the text must not also open its actions.
                cx.stop_propagation();
                follow(&links[ix], &clicks, window, cx);
            }
        });
    }
}

/// The rectangles text from `start` to `end` covers, one for each line.
fn line_rects(
    start: Point<Pixels>,
    end: Point<Pixels>,
    bounds: Bounds<Pixels>,
    line_height: Pixels,
) -> Vec<Bounds<Pixels>> {
    if start.y == end.y {
        return vec![Bounds::from_corners(
            start,
            Point::new(end.x, end.y + line_height),
        )];
    }
    let mut rects = vec![Bounds::from_corners(
        start,
        Point::new(bounds.right(), start.y + line_height),
    )];
    if end.y > start.y + line_height {
        rects.push(Bounds::from_corners(
            Point::new(bounds.left(), start.y + line_height),
            Point::new(bounds.right(), end.y),
        ));
    }
    rects.push(Bounds::from_corners(
        Point::new(bounds.left(), end.y),
        Point::new(end.x, end.y + line_height),
    ));
    rects
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    use caelum_core::markup::Span;
    use gpui::{
        AppContext as _, Context, IntoElement, Modifiers, Render, TestAppContext,
        VisualTestContext, point,
    };

    fn colors() -> RichColors {
        RichColors {
            text: gpui::black(),
            link: gpui::blue(),
            code: gpui::black(),
            background: gpui::white(),
        }
    }

    /// A message bubble with `rich` in it.
    struct Bubble {
        rich: Rich,
        pictures: Pictures,
        clicked: Rc<Cell<bool>>,
        opened: Rc<RefCell<Option<String>>>,
        revealed: Rc<Cell<bool>>,
        folded: Rc<RefCell<HashSet<usize>>>,
    }

    impl Render for Bubble {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let clicked = self.clicked.clone();
            let opened = self.opened.clone();
            let revealed = self.revealed.clone();
            let folds = self.folded.clone();
            let hide = (!revealed.get())
                .then(|| Rc::new(move |_: &mut Window, _: &mut App| revealed.set(true)) as _);
            div()
                .id("bubble")
                .w(px(400.))
                .on_click(move |_, _, _| clicked.set(true))
                .child(render(
                    &self.rich,
                    colors(),
                    "Mono".into(),
                    false,
                    Clicks {
                        link: Rc::new(move |url, _, _| *opened.borrow_mut() = Some(url.to_owned())),
                        reveal: hide,
                        fold: Rc::new(move |ix, window, _| {
                            let mut folds = folds.borrow_mut();
                            if !folds.remove(&ix) {
                                folds.insert(ix);
                            }
                            window.refresh();
                        }),
                        folded: Rc::new(self.folded.borrow().clone()),
                    },
                    &self.pictures,
                    0,
                ))
        }
    }

    struct Opened {
        cx: VisualTestContext,
        clicked: Rc<Cell<bool>>,
        opened: Rc<RefCell<Option<String>>>,
        revealed: Rc<Cell<bool>>,
    }

    fn open(rich: Rich, pictures: Pictures, cx: &mut TestAppContext) -> Opened {
        cx.update(gpui_base::init);
        let clicked = Rc::new(Cell::new(false));
        let opened = Rc::new(RefCell::new(None));
        let revealed = Rc::new(Cell::new(false));
        let window = cx.add_window(|window, cx| {
            let bubble = Bubble {
                rich,
                pictures,
                clicked: clicked.clone(),
                opened: opened.clone(),
                revealed: revealed.clone(),
                folded: Rc::default(),
            };
            gpui_base::Root::new(cx.new(|_| bubble), window, cx)
        });
        let mut cx = VisualTestContext::from_window(window.into(), cx);
        cx.update(|window, cx| {
            let _ = window.draw(cx);
        });
        Opened {
            cx,
            clicked,
            opened,
            revealed,
        }
    }

    /// Drags from `from` to `to` and gives what copying would.
    fn drag(cx: &mut VisualTestContext, from: (f32, f32), to: (f32, f32)) -> String {
        let px = gpui::px;
        let (from, to) = (point(px(from.0), px(from.1)), point(px(to.0), px(to.1)));
        cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::default());
        cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
        cx.update(gpui_base::TextSelection::selected_text)
    }

    #[gpui::test]
    fn a_link_opens_instead_of_a_click_on_the_bubble(cx: &mut TestAppContext) {
        let rich = Rich::plain("go https://example.org/a/long/page now");
        let Opened {
            mut cx,
            clicked,
            opened,
            ..
        } = open(rich, Pictures::default(), cx);
        // Inside the link.
        cx.simulate_click(point(px(90.), px(8.)), Modifiers::default());
        assert_eq!(
            opened.borrow().as_deref(),
            Some("https://example.org/a/long/page")
        );
        assert!(!clicked.get());
        // On "go", before it: the bubble's own click.
        *opened.borrow_mut() = None;
        cx.simulate_click(point(px(2.), px(8.)), Modifiers::default());
        assert!(clicked.get());
        assert!(opened.borrow().is_none());
    }

    #[gpui::test]
    fn a_spoiler_shows_when_clicked_and_not_before(cx: &mut TestAppContext) {
        let secret = "https://example.org/a/long/page";
        let mut rich = Rich::plain(&format!("go {secret} now"));
        rich.blocks[0].spans.push(Span {
            range: 3..3 + secret.len(),
            style: Style::Spoiler,
        });
        let Opened {
            mut cx,
            clicked,
            opened,
            revealed,
        } = open(rich, Pictures::default(), cx);
        // Selecting it gives nothing away.
        let copied = drag(&mut cx, (1., 8.), (399., 300.));
        assert_eq!(copied, format!("go {} now", "•".repeat(secret.len())));
        cx.simulate_click(point(px(390.), px(200.)), Modifiers::default());
        clicked.set(false);
        // The link inside does not open while it is hidden.
        cx.simulate_click(point(px(60.), px(8.)), Modifiers::default());
        assert!(revealed.get());
        assert!(opened.borrow().is_none());
        assert!(!clicked.get());
        cx.update(|window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        });
        cx.simulate_click(point(px(60.), px(8.)), Modifiers::default());
        assert_eq!(opened.borrow().as_deref(), Some(secret));
    }

    #[gpui::test]
    fn a_part_unfolds_when_its_summary_is_clicked(cx: &mut TestAppContext) {
        let mut rich = Rich::plain("before");
        let mut line = Block::new(BlockKind::Summary { open: false }, "The log");
        rich.blocks.push(line.clone());
        let mut inside = Block::new(BlockKind::Paragraph, "inside");
        inside.depth = 1;
        rich.blocks.push(inside);
        line.text = "Nothing".into();
        rich.blocks.push(line);
        let Opened {
            mut cx, clicked, ..
        } = open(rich, Pictures::default(), cx);
        let mut copied = |click: bool| {
            if click {
                let at = cx.debug_bounds("fold-1").unwrap().center();
                cx.simulate_click(at, Modifiers::default());
                cx.update(|window, cx| {
                    window.refresh();
                    let _ = window.draw(cx);
                });
            }
            let text = drag(&mut cx, (1., 4.), (399., 300.));
            // Ends the selection.
            cx.simulate_click(point(px(390.), px(250.)), Modifiers::default());
            text
        };
        assert_eq!(copied(false), "before\nThe log\nNothing");
        clicked.set(false);
        assert_eq!(copied(true), "before\nThe log\ninside\nNothing");
        assert_eq!(copied(true), "before\nThe log\nNothing");
        assert!(!clicked.get());
    }

    #[gpui::test]
    fn a_button_copies_a_whole_code_block(cx: &mut TestAppContext) {
        let mut rich = Rich::plain("run this:");
        let code = "cargo build\ncargo test";
        rich.blocks.push(Block::new(BlockKind::Code, code));
        let Opened {
            mut cx, clicked, ..
        } = open(rich, Pictures::default(), cx);
        let button = cx.debug_bounds("copy-code-1").unwrap();
        cx.simulate_click(button.center(), Modifiers::default());
        let copied = cx.read_from_clipboard().and_then(|item| item.text());
        assert_eq!(copied.as_deref(), Some(code));
        assert!(!clicked.get());
    }

    const WAVE: &str = "mxc://example.org/wave";

    fn picture() -> Picture {
        let bytes = include_bytes!("../../caelum-image/tests/images/two.png");
        Picture::new(
            imagesize::ImageType::Png,
            std::sync::Arc::new(bytes.to_vec()),
        )
    }

    /// "hi :wave: https://example.org/a/long/page", its emoji pictured.
    fn waving() -> (Rich, Pictures) {
        let mut rich = Rich::plain("hi :wave: https://example.org/a/long/page");
        rich.blocks[0].spans.push(Span {
            range: 3..9,
            style: Style::Emoticon(WAVE.into()),
        });
        (rich, Pictures::from([(WAVE.to_owned(), picture())]))
    }

    #[gpui::test]
    fn a_link_beside_custom_emoji_opens_instead_of_the_bubble_actions(cx: &mut TestAppContext) {
        let (rich, pictures) = waving();
        let Opened {
            mut cx,
            clicked,
            opened,
            ..
        } = open(rich, pictures, cx);
        cx.simulate_click(point(px(150.), px(8.)), Modifiers::default());
        assert_eq!(
            opened.borrow().as_deref(),
            Some("https://example.org/a/long/page")
        );
        assert!(!clicked.get());
    }

    /// Messages as the timeline shows them: each under its sender's name.
    struct Timeline(Vec<(&'static str, Rich)>, Pictures);

    impl Render for Timeline {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let messages = self.0.iter().enumerate().map(|(ix, (name, rich))| {
                let order = crate::app::message_order(ix);
                div()
                    .id(("message", ix))
                    .flex()
                    .flex_col()
                    .child(crate::widgets::selectable_in_order(
                        "name",
                        *name,
                        order + 1,
                    ))
                    .child(render(
                        rich,
                        colors(),
                        "Mono".into(),
                        false,
                        Clicks {
                            link: Rc::new(|_, _, _| {}),
                            reveal: None,
                            fold: Rc::new(|_, _, _| {}),
                            folded: Rc::default(),
                        },
                        &self.1,
                        order + 2,
                    ))
            });
            div().w(px(400.)).flex().flex_col().children(messages)
        }
    }

    #[gpui::test]
    fn copying_messages_keeps_their_order_and_emoji_shortcodes(cx: &mut TestAppContext) {
        cx.update(gpui_base::init);
        let (waving, pictures) = waving();
        let mut first = Rich::plain("first");
        first.blocks.extend(waving.blocks);
        let messages = vec![("Ana", first), ("Kofi", Rich::plain("last"))];
        let window = cx.add_window(|window, cx| {
            gpui_base::Root::new(cx.new(|_| Timeline(messages, pictures)), window, cx)
        });
        let mut cx = VisualTestContext::from_window(window.into(), cx);
        cx.update(|window, cx| {
            let _ = window.draw(cx);
        });
        assert_eq!(
            drag(&mut cx, (1., 8.), (399., 300.)),
            "Ana\nfirst\nhi :wave: https://example.org/a/long/page\nKofi\nlast"
        );
    }

    fn formula(tex: &str, own_line: bool, [width, height, depth]: [i32; 3]) -> Style {
        let tall = height + depth;
        Style::Math(Arc::new(Formula {
            tex: tex.into(),
            own_line,
            svg: format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{tall}"><rect width="{width}" height="{tall}"/></svg>"#
            ),
            width: width as u32,
            height,
            depth,
        }))
    }

    fn block(text: &str, spans: &[(&str, Style)]) -> Block {
        let mut block = Block::new(BlockKind::Paragraph, text);
        for (part, style) in spans {
            let at = text.find(part).unwrap();
            block.spans.push(Span {
                range: at..at + part.len(),
                style: style.clone(),
            });
        }
        block
    }

    #[gpui::test]
    fn formulas_and_pictures_are_copied_as_the_text_they_stand_for(cx: &mut TestAppContext) {
        let photo = |own_line| {
            Style::Picture(Arc::new(TextPicture {
                key: WAVE.into(),
                own_line,
                width: None,
                height: (!own_line).then_some(24),
            }))
        };
        let rich = Rich {
            blocks: vec![
                block(
                    r"So \frac{ä}{b} by Ana 🎉 ok",
                    &[
                        (
                            r"\frac{ä}{b}",
                            formula(r"\frac{ä}{b}", false, [600, 900, 400]),
                        ),
                        ("Ana 🎉", photo(false)),
                    ],
                ),
                block(
                    "x^2\n+1",
                    &[("x^2\n+1", formula("x^2\n+1", true, [3000, 1200, 500]))],
                ),
                block("the garden", &[("the garden", photo(true))]),
                block("end", &[]),
            ],
        };
        let pictures = Pictures::from([(WAVE.to_owned(), picture())]);
        let Opened {
            mut cx, clicked, ..
        } = open(rich, pictures, cx);
        assert_eq!(
            drag(&mut cx, (1., 8.), (399., 500.)),
            "So \\frac{ä}{b} by Ana 🎉 ok\nx^2\n+1\nthe garden\nend"
        );
        // A click on a formula is one on the bubble, and selects nothing.
        cx.simulate_click(point(px(390.), px(590.)), Modifiers::default());
        clicked.set(false);
        cx.simulate_click(point(px(20.), px(45.)), Modifiers::default());
        assert!(clicked.get());
        assert_eq!(cx.update(gpui_base::TextSelection::selected_text), "");
    }

    fn cell(row: usize, column: usize, text: &str) -> Block {
        let mut block = Rich::plain(text).blocks.remove(0);
        block.cell = Some(caelum_core::markup::Cell {
            table: 0,
            row,
            column,
            header: row == 0,
        });
        block
    }

    #[gpui::test]
    fn the_columns_of_a_table_stand_under_each_other(cx: &mut TestAppContext) {
        let words = "many words that take more than the line has room for";
        let mut rich = Rich::plain("Results");
        rich.blocks.extend([
            cell(0, 0, "Who"),
            cell(0, 1, "What"),
            // Nothing in the middle.
            cell(1, 0, "Kofi"),
            cell(1, 2, words),
            cell(2, 1, "https://e.org"),
        ]);
        rich.blocks.push(Block::new(BlockKind::Paragraph, "Bye"));
        let Opened { mut cx, opened, .. } = open(rich, Pictures::default(), cx);
        let table = cx.debug_bounds("table-1").unwrap();
        assert!(table.size.width <= px(400.), "{table:?}");
        let mut row = |ix| cx.debug_bounds(["table-row-0", "table-row-1", "table-row-2"][ix]);
        let rows = [0, 1, 2].map(|ix| row(ix).unwrap());
        assert!(rows.iter().all(|row| row.size.width == rows[0].size.width));
        // The long text wraps, and nothing else does.
        assert!(rows[1].size.height > rows[0].size.height * 2.);
        assert!(rows[2].size.height < rows[0].size.height * 1.5);
        let copied = drag(&mut cx, (1., 8.), (399., 590.));
        let expected = format!("Results\nWho\nWhat\nKofi\n{words}\nhttps://e.org\nBye");
        assert_eq!(copied, expected);
        cx.simulate_click(point(px(390.), px(595.)), Modifiers::default());
        // The link is in the second column, past the widest name.
        let at = point(rows[2].left() + px(90.), rows[2].center().y);
        cx.simulate_click(at, Modifiers::default());
        assert_eq!(opened.borrow().as_deref(), Some("https://e.org"));
    }

    #[gpui::test]
    fn a_table_too_wide_for_its_place_scrolls(cx: &mut TestAppContext) {
        let mut rich = Rich::default();
        for column in 0..12 {
            rich.blocks.push(cell(0, column, "Wednesday"));
            rich.blocks[column].cell.as_mut().unwrap().column = column;
        }
        let Opened { mut cx, .. } = open(rich, Pictures::default(), cx);
        let table = cx.debug_bounds("table-0").unwrap();
        let row = cx.debug_bounds("table-row-0").unwrap();
        assert!(table.size.width <= px(400.), "{table:?}");
        assert!(row.size.width > px(700.), "{row:?}");
        // On one line all the same.
        assert!(row.size.height < px(40.), "{row:?}");
        let scroll = |cx: &mut VisualTestContext, x: f32, y: f32| {
            cx.simulate_event(gpui::ScrollEvent {
                position: table.center(),
                delta: gpui::ScrollDelta::Pixels(point(px(x), px(y))),
                ..Default::default()
            });
            cx.update(|window, cx| {
                window.refresh();
                let _ = window.draw(cx);
            });
            cx.debug_bounds("table-row-0").unwrap().left()
        };
        // Up and down is for the conversation.
        assert_eq!(scroll(&mut cx, 0., -30.), row.left());
        assert_eq!(scroll(&mut cx, -30., 0.), row.left() - px(30.));
    }

    #[gpui::test]
    fn raised_and_lowered_words_are_smaller_and_copied_as_they_are(cx: &mut TestAppContext) {
        let text = "x2 and H2O, as one two said";
        let rich = Rich {
            blocks: vec![{
                let mut block = Block::new(BlockKind::Paragraph, text);
                block.spans = vec![
                    Span {
                        range: 1..2,
                        style: Style::Superscript,
                    },
                    Span {
                        range: 7..10,
                        style: Style::Underline,
                    },
                    Span {
                        range: 8..9,
                        style: Style::Subscript,
                    },
                    Span {
                        range: 15..22,
                        style: Style::Superscript,
                    },
                ];
                block
            }],
        };
        let found: Vec<_> = scripts(&rich.blocks[0])
            .into_iter()
            .map(|(range, rise)| (&text[range], rise > 0.))
            .collect();
        assert_eq!(
            found,
            [("2", true), ("2", false), ("one", true), ("two", true)]
        );
        let Opened { mut cx, .. } = open(rich, Pictures::default(), cx);
        assert_eq!(drag(&mut cx, (1., 8.), (399., 300.)), text);
    }

    /// The place where a line wraps counts as the end of the line before.
    #[gpui::test]
    fn a_picture_shows_where_the_text_wraps_before_it(cx: &mut TestAppContext) {
        let words = "word ".repeat(40);
        let face = Style::Picture(Arc::new(TextPicture {
            key: WAVE.into(),
            own_line: false,
            width: None,
            height: Some(20),
        }));
        let line = |cx: &mut TestAppContext, before: usize| {
            let text = format!("{}Ana end", &words[..before * 5]);
            let rich = Rich {
                blocks: vec![block(&text, &[("Ana", face.clone())])],
            };
            let pictures = Pictures::from([(WAVE.to_owned(), picture())]);
            let Opened { mut cx, .. } = open(rich, pictures, cx);
            cx.debug_bounds("inset-0").map(|bounds| bounds.origin.y)
        };
        // Whichever word the first line ends with, it is on one of the two.
        let found: Vec<_> = (1..20).map(|before| line(cx, before)).collect();
        assert!(found.iter().all(Option::is_some), "{found:?}");
        assert!(found.first() < found.last());
    }

    #[test]
    fn what_is_among_words_gets_the_room_and_the_line_it_takes() {
        let laid_out = |block: &Block, pictures: &Pictures| {
            let text = LinkText::new(
                "text",
                block,
                colors(),
                false,
                Clicks {
                    link: Rc::new(|_, _, _| {}),
                    reveal: None,
                    fold: Rc::new(|_, _, _| {}),
                    folded: Rc::default(),
                },
                pictures,
            );
            let rooms: Vec<_> = text.insets.iter().map(|inset| inset.room).collect();
            (rooms, text.line())
        };
        let none = Pictures::new();
        // It fits the line as it is.
        let low = block(
            "a x^2 b",
            &[("x^2", formula("x^2", false, [1050, 870, 50]))],
        );
        let (rooms, line) = laid_out(&low, &none);
        assert!(
            rooms.len() == 1 && (1.05..1.3).contains(&rooms[0]),
            "{rooms:?}"
        );
        assert_eq!(line, None);
        // The line has to reach 2 em above where text stands.
        let tall = block(
            "a x^2 b",
            &[("x^2", formula("x^2", false, [1050, 2000, 50]))],
        );
        let (_, line) = laid_out(&tall, &none);
        let (line, inter) = (line.unwrap(), 0.96875 - 0.2412);
        assert!(((line + inter) / 2. - 2.).abs() < 0.01, "{line}");
        // The largest there is.
        let widest = Formula::WIDEST_AMONG_WORDS as i32;
        let wide = block(
            "a x^2 b",
            &[("x^2", formula("x^2", false, [widest, 700, 0]))],
        );
        assert_eq!(laid_out(&wide, &none).0.len(), 1);
        // A picture shows once it is there, and not in code.
        let photo = Style::Picture(Arc::new(TextPicture {
            key: WAVE.into(),
            own_line: false,
            width: None,
            height: Some(28),
        }));
        let mut photo = block("by Ana", &[("Ana", photo)]);
        assert!(laid_out(&photo, &none).0.is_empty());
        let there = Pictures::from([(WAVE.to_owned(), picture())]);
        let (rooms, line) = laid_out(&photo, &there);
        assert_eq!((rooms.len(), line), (1, Some(30. / 14.)));
        photo.kind = BlockKind::Code;
        assert!(laid_out(&photo, &there).0.is_empty());
    }

    #[test]
    fn pictures_keep_their_shape_and_stay_small() {
        let (own_width, own_height) = picture().size().unwrap();
        let aspect = own_width / own_height;
        let shown = |width, height| {
            let wanted = TextPicture {
                key: WAVE.into(),
                own_line: true,
                width,
                height,
            };
            let (width, height) = shown_size(&wanted, &picture(), PICTURE).unwrap();
            assert!((width / height - aspect).abs() < 0.01);
            assert!(width < PICTURE.0 + 0.01 && height < PICTURE.1 + 0.01);
            (width, height)
        };
        assert_eq!(shown(None, None), (own_width, own_height));
        assert_eq!(shown(Some(48), None).0, 48.);
        assert_eq!(shown(Some(1), Some(60)).1, 60.);
        shown(Some(9999), None);
        shown(None, Some(9999));
    }

    #[test]
    fn only_loaded_custom_emoji_with_a_shortcode_become_pictures() {
        let text = ":ok: :wave: :gone: blob :a:b: :: :ünï: `:ok:`";
        let mut block = Block::new(BlockKind::Paragraph, text);
        for (name, key) in [
            (":ok:", WAVE),
            (":wave:", WAVE),
            // Not loaded.
            (":gone:", "mxc://example.org/gone"),
            // Not a shortcode.
            ("blob", WAVE),
            (":a:b:", WAVE),
            ("::", WAVE),
            (":ünï:", WAVE),
        ] {
            let at = text.find(name).unwrap();
            block.spans.push(Span {
                range: at..at + name.len(),
                style: Style::Emoticon(key.into()),
            });
        }
        let pictures = Pictures::from([(WAVE.to_owned(), picture())]);
        let found: Vec<_> = emoticons(&block, &pictures)
            .into_iter()
            .map(|(range, _)| &text[range])
            .collect();
        assert_eq!(found, [":ok:", ":wave:"]);
        // Code shows its text as it is.
        block.kind = BlockKind::Code;
        assert!(emoticons(&block, &pictures).is_empty());
    }

    #[test]
    fn the_innermost_color_counts_and_can_always_be_read() {
        let span = |range, style| Span { range, style };
        let mut block = Block::new(BlockKind::Paragraph, "ab cd ef gh ij");
        block.spans = vec![
            // Inner spans come first, as the HTML reader has them.
            span(0..2, Style::Color(0x800000)),
            span(0..5, Style::Color(0x000080)),
            // White on the white background.
            span(6..8, Style::Color(0xffffff)),
            span(9..11, Style::Background(0x000000)),
            span(12..14, Style::Color(0x800000)),
            span(12..14, Style::Link("https://example.org".into())),
        ];
        let found = highlights(&block, colors(), false);
        let color = |ix: usize| found[ix].1.color.unwrap();
        let ranges: Vec<_> = found.iter().map(|(range, _)| range.clone()).collect();
        assert_eq!(ranges, [0..2, 2..5, 6..8, 9..11, 12..14]);
        assert_eq!(color(0), Hsla::from(gpui::rgb(0x800000)));
        assert_eq!(color(1), Hsla::from(gpui::rgb(0x000080)));
        assert!(color(2).l < 0.6);
        assert!(color(3).l > 0.4);
        assert_eq!(color(4), colors().link);
        // Hidden text does not show, whatever color it has.
        block.spans.push(span(0..14, Style::Spoiler));
        let hidden = highlights(&block, colors(), true);
        assert!(hidden.iter().all(|(_, s)| s.color.unwrap().a == 0.));
    }

    #[test]
    fn overlapping_spans_become_pieces_with_both_styles() {
        let mut block = Block::new(BlockKind::Paragraph, "ab cd ef");
        block.spans = vec![
            Span {
                range: 0..5,
                style: Style::Bold,
            },
            Span {
                range: 3..8,
                style: Style::Italic,
            },
        ];
        let pieces: Vec<_> = highlights(&block, colors(), false)
            .into_iter()
            .map(|(r, s)| (r, s.font_weight.is_some(), s.font_style.is_some()))
            .collect();
        assert_eq!(
            pieces,
            vec![(0..3, true, false), (3..5, true, true), (5..8, false, true)]
        );
    }
}
