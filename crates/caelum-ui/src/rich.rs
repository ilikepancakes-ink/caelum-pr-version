// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Message text with its formatting: paragraphs, quotes and code blocks,
//! bold, italic, struck-through, colored and code ranges, links that open
//! when clicked, custom emoji among the words, and parts that unfold.

use std::cell::Cell;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

use crate::zoom::px;
use caelum_core::markup::{Block, BlockKind, Rich, Style};
use gpui::accesskit::{Action, Node, NodeId, Role};
use gpui::{
    A11ySubtreeBuilder, AnyElement, App, AvailableSpace, Bounds, ClipboardItem, CursorStyle,
    Element, ElementId, FontStyle, FontWeight, GlobalElementId, HighlightStyle, Hitbox,
    HitboxBehavior, Hsla, InspectorElementId, InteractiveElement as _, IntoElement, LayoutId,
    MouseButton, MouseDownEvent, MouseUpEvent, ParentElement as _, Pixels, Point, RenderOnce,
    SharedString, StatefulInteractiveElement as _, StrikethroughStyle, Styled as _, StyledText,
    Task, UnderlineStyle, Window, div, point, size,
};

use crate::icons::{Icon, icon};
use crate::images::Picture;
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

/// The loaded pictures of custom emoji, by key.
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

/// `rich` as blocks one under another. Custom emoji whose picture is in
/// `pictures` show as that picture. The blocks are at `order` and after among
/// the texts a selection takes in (see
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
    div().flex().flex_col().gap_1().min_w_0().children(
        rich.unfolded(|ix| clicks.folded.contains(&ix))
            .map(|(ix, block, open)| {
                let text = LinkText::new(
                    ("block", ix),
                    block,
                    colors,
                    italic,
                    clicks.clone(),
                    pictures,
                )
                .in_order(order + ix as u64);
                let cell = div().min_w_0().cursor_text().child(text);
                let cell = match block.kind {
                    BlockKind::Paragraph => cell,
                    BlockKind::Summary { .. } => {
                        return summary(ix, block, open, cell, colors, &clicks);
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
                            .font_family(mono.clone())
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
            }),
    )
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

/// One block's text, styled, selectable on desktops, with clickable links
/// and custom emoji among its words.
///
/// GPUI lays out text without pictures in it, so a custom emoji keeps its
/// `:shortcode:` as text, drawn in a font of nothing that makes room for the
/// picture, and the picture is painted there. Selecting and copying it gives
/// the shortcode, as in other clients.
pub struct LinkText {
    id: ElementId,
    text: SharedString,
    styled: StyledText,
    links: Vec<(Range<usize>, Target)>,
    emoticons: Vec<(Range<usize>, Picture)>,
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
        let emoticons = emoticons(block, pictures);
        let mut highlights = highlights(block, colors, clicks.reveal.is_some());
        if italic {
            if highlights.is_empty() {
                highlights.push((0..text.len(), HighlightStyle::default()));
            }
            for (_, style) in &mut highlights {
                style.font_style = Some(FontStyle::Italic);
            }
        }
        // A custom emoji's span edges make it pieces of its own, so its
        // color and font take in nothing else.
        for (range, style) in &mut highlights {
            if emoticons
                .iter()
                .any(|(emoticon, _)| emoticon.start <= range.start && range.end <= emoticon.end)
            {
                style.color = Some(gpui::transparent_black());
            }
        }
        let family: SharedString = EMOTICON_FAMILY.into();
        let fonts: Vec<_> = emoticons
            .iter()
            .map(|(range, _)| (range.clone(), family.clone()))
            .collect();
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
            styled: StyledText::new(text.clone())
                .with_highlights(highlights)
                .with_font_family_overrides(fonts),
            text,
            links,
            emoticons,
            clicks,
            order: 0,
        }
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
    let (mut strike, mut link, mut secret) = (false, false, false);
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
            // See `LinkText`.
            Style::Emoticon(_) => {}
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
    style.underline = link.then_some(UnderlineStyle {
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
    pressed: Rc<Cell<Option<usize>>>,
}

struct Retained {
    state: TextState,
    _refresh: Option<gpui::Subscription>,
}

pub struct LinkPrepaint {
    links: Vec<(Hitbox, usize)>,
    pictures: Vec<AnyElement>,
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
        let state = window.with_element_state(
            global_id.expect("LinkText has an id"),
            |retained: Option<Retained>, window| {
                let retained = retained.unwrap_or_else(|| {
                    let (selection, refresh) = if SELECTABLE {
                        let handle = gpui_base::TextSelectionHandle::new(self.text.clone(), cx);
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
            },
        );
        if let Some(handle) = &state.selection {
            handle.set_fallback_copy_text(self.text.to_string(), cx);
        }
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
            let registration = gpui_base::TextSelectionRegistration::new(hitbox, bounds)
                .with_document_order(self.order)
                .with_text_bounds(vec![bounds])
                .with_rendered_element(handle, window, cx);
            handle.register(registration, window, cx);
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
        for (range, picture) in &self.emoticons {
            let (Some(start), Some(end)) = (
                layout.position_for_index(range.start),
                layout.position_for_index(range.end),
            ) else {
                continue;
            };
            // Nothing inside a shortcode lets the line break there.
            if start.y != end.y {
                continue;
            }
            let room = end.x - start.x;
            let side = room.min(line_height);
            if side <= Pixels::ZERO {
                continue;
            }
            let origin = point(
                start.x + (room - side) / 2.,
                start.y + (line_height - side) / 2.,
            );
            let mut element = picture
                .clone()
                .contain(
                    f32::from(side) / crate::zoom::factor(),
                    f32::from(side) / crate::zoom::factor(),
                )
                .into_any_element();
            let space = size(
                AvailableSpace::Definite(side),
                AvailableSpace::Definite(side),
            );
            element.prepaint_as_root(origin, space, window, cx);
            pictures.push(element);
        }
        LinkPrepaint {
            links,
            pictures,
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
    use std::cell::RefCell;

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
