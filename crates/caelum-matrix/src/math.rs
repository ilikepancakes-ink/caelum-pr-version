// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Draws the formulas of messages, which are in TeX ([MSC2191]).
//!
//! RaTeX lays a formula out as KaTeX does and says which glyphs and lines go
//! where; the glyphs' outlines come from KaTeX's fonts, bundled with it. The
//! drawing has one color, which is the text's where it shows.
//!
//! Formulas come from strangers, so whatever is odd about one has to end in
//! `None`: the message then shows the text its sender put beside it.
//!
//! [MSC2191]: https://github.com/matrix-org/matrix-spec-proposals/pull/2191

use std::fmt::Write as _;
use std::sync::Arc;

use caelum_core::markup::Formula;
use ratex_layout::{LayoutOptions, layout, to_display_list, validate_layout};
use ratex_types::display_item::DisplayItem;
use ratex_types::math_style::MathStyle;
use ratex_types::path_command::PathCommand;
use ttf_parser::Face;

/// Longer formulas show as text. A page of equations fits.
const LONGEST: usize = 4000;
/// Larger ones, in ems, do too.
const WIDEST: f64 = 200.;
const TALLEST: f64 = 40.;
/// Room around a formula, in ems, so that no edge is cut off.
const MARGIN: f64 = 0.04;
/// A formula is drawn with this many units to the em.
const UNITS: f64 = 1000.;
/// How thick lines are that come without a thickness, in ems.
const STROKE: f64 = 0.04;
/// A box filled with a color is drawn this much of the text's, as otherwise
/// what is in it would not show.
const FILL: &str = "0.2";
/// Lines are thinner than this, in ems, and filled boxes are not.
const THIN: f64 = 0.15;

/// `tex` as a picture, or `None` where it is no TeX that can be drawn.
/// `display` sets it as on a line of its own, else as among words.
pub fn draw(tex: &str, display: bool) -> Option<Arc<Formula>> {
    let tex = tex.trim();
    if tex.is_empty() || tex.len() > LONGEST {
        return None;
    }
    let nodes = ratex_parser::parse(tex).ok()?;
    let style = if display {
        MathStyle::Display
    } else {
        MathStyle::Text
    };
    let laid_out = layout(
        &nodes,
        &LayoutOptions {
            style,
            ..LayoutOptions::default()
        },
    );
    let sized = |size: f64, most: f64| size.is_finite() && size <= most;
    if !sized(laid_out.width, WIDEST)
        || !sized(laid_out.height, TALLEST)
        || !sized(laid_out.depth, TALLEST)
    {
        return None;
    }
    validate_layout(&laid_out).ok()?;
    let list = to_display_list(&laid_out);

    let mut drawing = Drawing::default();
    // The baseline is where the drawing's y is 0.
    drawing.ink.take(0., -list.height);
    drawing.ink.take(list.width, list.depth);
    for item in &list.items {
        drawing.item(item, list.height)?;
    }
    if drawing.paths.is_empty() {
        return None;
    }
    let Ink {
        left,
        top,
        right,
        bottom,
    } = drawing.ink;
    if ![left, top, right, bottom].iter().all(|at| at.is_finite()) {
        return None;
    }
    let units = |ems: f64| (ems * UNITS).ceil();
    let (left, right) = (units(MARGIN - left), units(right + MARGIN));
    let (height, depth) = (units(MARGIN - top), units(bottom + MARGIN));
    if left + right > WIDEST * UNITS || height + depth > TALLEST * UNITS {
        return None;
    }
    let (width, tall) = (left + right, height + depth);
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{tall}" viewBox="{} {} {width} {tall}">{}</svg>"#,
        -left, -height, drawing.paths,
    );
    Some(Arc::new(Formula {
        tex: tex.to_owned(),
        own_line: display || width > f64::from(Formula::WIDEST_AMONG_WORDS),
        svg,
        width: width as u32,
        // Something may be all below the line, or above it.
        height: height as i32,
        depth: depth as i32,
    }))
}

/// How far what is drawn reaches, in ems.
#[derive(Default)]
struct Ink {
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
}

impl Ink {
    fn take(&mut self, x: f64, y: f64) {
        self.left = self.left.min(x);
        self.right = self.right.max(x);
        self.top = self.top.min(y);
        self.bottom = self.bottom.max(y);
    }
}

#[derive(Default)]
struct Drawing {
    /// SVG elements.
    paths: String,
    ink: Ink,
}

impl Drawing {
    /// Adds `item` of a formula whose baseline is `baseline` below its top.
    /// `None` when it cannot be drawn.
    fn item(&mut self, item: &DisplayItem, baseline: f64) -> Option<()> {
        match item {
            DisplayItem::GlyphPath {
                x,
                y,
                scale,
                font,
                char_code,
                color,
            } if color.a > 0. => {
                let mut path = Path {
                    x: *x,
                    y: y - baseline,
                    scale: *scale,
                    up: -1.,
                    data: String::new(),
                    ink: &mut self.ink,
                };
                glyph(font, *char_code, &mut path)?;
                let data = path.data;
                // A space, say.
                if !data.is_empty() {
                    self.path(&data, "");
                }
            }
            DisplayItem::Line {
                x,
                y,
                width,
                thickness,
                color,
                dashed,
            } if color.a > 0. => {
                let top = y - baseline - thickness / 2.;
                if !dashed {
                    self.rect(*x, top, *width, *thickness, "");
                    return Some(());
                }
                let dash = thickness * 3.;
                let mut at = 0.;
                // A line has at most this many dashes, else it is odd.
                if !(dash > 0. && width / dash < 2000.) {
                    return None;
                }
                while at < *width {
                    self.rect(x + at, top, dash.min(width - at), *thickness, "");
                    at += dash * 2.;
                }
            }
            DisplayItem::Rect {
                x,
                y,
                width,
                height,
                color,
            } if color.a > 0. => {
                let filled = width.min(*height) > THIN;
                let attributes = match filled {
                    true => format!(r#" fill-opacity="{FILL}""#),
                    false => String::new(),
                };
                self.rect(*x, y - baseline, *width, *height, &attributes);
            }
            DisplayItem::Path {
                x,
                y,
                commands,
                fill,
                color,
            } if color.a > 0. => {
                // Each part on its own: where two overlap there is no hole.
                let parts: Vec<&[PathCommand]> = if *fill {
                    commands
                        .chunk_by(|_, next| !matches!(next, PathCommand::MoveTo { .. }))
                        .collect()
                } else {
                    vec![commands]
                };
                for part in parts {
                    let mut path = Path {
                        x: *x,
                        y: y - baseline,
                        scale: 1.,
                        up: 1.,
                        data: String::new(),
                        ink: &mut self.ink,
                    };
                    for command in part {
                        path.command(command);
                    }
                    let data = path.data;
                    if data.is_empty() {
                        continue;
                    }
                    if *fill {
                        self.path(&data, "");
                    } else {
                        let width = STROKE * UNITS;
                        self.path(
                            &data,
                            &format!(
                                r##" fill="none" stroke="#000" stroke-width="{width}" stroke-linecap="round" stroke-linejoin="round""##
                            ),
                        );
                    }
                }
            }
            // It takes room, but does not show.
            DisplayItem::GlyphPath { .. }
            | DisplayItem::Line { .. }
            | DisplayItem::Rect { .. }
            | DisplayItem::Path { .. } => {}
        }
        Some(())
    }

    fn path(&mut self, data: &str, attributes: &str) {
        let _ = write!(self.paths, r#"<path d="{data}"{attributes}/>"#);
    }

    fn rect(&mut self, x: f64, y: f64, width: f64, height: f64, attributes: &str) {
        self.ink.take(x, y);
        self.ink.take(x + width, y + height);
        let _ = write!(
            self.paths,
            r#"<rect x="{:.0}" y="{:.0}" width="{:.0}" height="{:.0}"{attributes}/>"#,
            x * UNITS,
            y * UNITS,
            width * UNITS,
            // The thinnest line is there still.
            (height * UNITS).max(1.),
        );
    }
}

/// The path of an SVG, from one whose origin is at `x`, `y` and which is
/// `scale` times as large, with `up` of -1 where its y grows upwards.
struct Path<'a> {
    x: f64,
    y: f64,
    scale: f64,
    up: f64,
    data: String,
    ink: &'a mut Ink,
}

impl Path<'_> {
    /// Adds a command and the points after it.
    fn add(&mut self, command: char, points: &[(f64, f64)]) {
        self.data.push(command);
        for (x, y) in points {
            // What KaTeX stretches is drawn far longer than it shows.
            let shows = x.abs() < TALLEST && y.abs() < TALLEST;
            let x = self.x + x * self.scale;
            let y = self.y + y * self.scale * self.up;
            if shows {
                self.ink.take(x, y);
            }
            let _ = write!(self.data, " {:.0} {:.0}", x * UNITS, y * UNITS);
        }
    }

    fn command(&mut self, command: &PathCommand) {
        match *command {
            PathCommand::MoveTo { x, y } => self.add('M', &[(x, y)]),
            PathCommand::LineTo { x, y } => self.add('L', &[(x, y)]),
            PathCommand::QuadTo { x1, y1, x, y } => self.add('Q', &[(x1, y1), (x, y)]),
            PathCommand::CubicTo {
                x1,
                y1,
                x2,
                y2,
                x,
                y,
            } => self.add('C', &[(x1, y1), (x2, y2), (x, y)]),
            PathCommand::Close => self.add('Z', &[]),
        }
    }
}

/// Adds the outline of a character to `path`. `None` when no font has it.
fn glyph(font: &str, code: u32, path: &mut Path) -> Option<()> {
    let id = ratex_font::FontId::parse(font)?;
    let character = ratex_font::katex_ttf_glyph_char(id, code);
    let outline = |file: &str, path: &mut Path| {
        let bytes = match ratex_katex_fonts::ttf_bytes(file)? {
            std::borrow::Cow::Borrowed(bytes) => bytes,
            std::borrow::Cow::Owned(_) => return None,
        };
        let face = Face::parse(bytes, 0).ok()?;
        let glyph = face.glyph_index(character)?;
        let mut outline = Outline {
            path,
            em: f64::from(face.units_per_em()),
        };
        // `None` is a glyph without one, such as a space.
        let _ = face.outline_glyph(glyph, &mut outline);
        Some(())
    };
    outline(&format!("KaTeX_{font}.ttf"), path)
        // Some characters are only in the main one.
        .or_else(|| outline("KaTeX_Main-Regular.ttf", path))
        .or_else(|| character.is_whitespace().then_some(()))
}

struct Outline<'a, 'b> {
    path: &'a mut Path<'b>,
    em: f64,
}

impl Outline<'_, '_> {
    fn at(&self, x: f32, y: f32) -> (f64, f64) {
        (f64::from(x) / self.em, f64::from(y) / self.em)
    }
}

impl ttf_parser::OutlineBuilder for Outline<'_, '_> {
    fn move_to(&mut self, x: f32, y: f32) {
        let to = self.at(x, y);
        self.path.add('M', &[to]);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let to = self.at(x, y);
        self.path.add('L', &[to]);
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let points = [self.at(x1, y1), self.at(x, y)];
        self.path.add('Q', &points);
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let points = [self.at(x1, y1), self.at(x2, y2), self.at(x, y)];
        self.path.add('C', &points);
    }

    fn close(&mut self) {
        self.path.add('Z', &[]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_formula_knows_how_large_it_is() {
        let x = draw("x", false).unwrap();
        assert!((500..750).contains(&x.width), "{x:?}");
        assert!((400..550).contains(&x.height) && (0..100).contains(&x.depth));
        assert!(!x.own_line && x.svg.contains("<path"));
        let sum = |display| draw(r"\sum_{i=0}^n i", display).unwrap();
        // The limits are above and below it where there is room.
        assert!(sum(true).height + sum(true).depth > 2 * (sum(false).height + sum(false).depth));
        assert!(sum(true).own_line);
        // Too wide to be among words.
        assert!(draw(&"x+".repeat(15), false).unwrap().own_line);
        // What reaches out of its box is in the drawing.
        let over = draw(r"\smash{\frac{a}{b}}", false).unwrap();
        assert!(over.height > 700, "{over:?}");
    }

    #[test]
    fn what_senders_write_is_drawn() {
        for tex in [
            r"\begin{pmatrix}a&b\\c&d\end{pmatrix}",
            r"f(x)=\begin{cases}1&x\in\mathbb{Q}\\0&\text{otherwise, für ß}\end{cases}",
            r"\sqrt[3]{\frac{x}{1+\sqrt{y}}}\overbrace{a+b}^{n}\widehat{abc}",
            r"\begin{array}{c|c:c}1&2&3\\\hline 4&5&6\end{array}\colorbox{yellow}{$x$}",
            r"A\xrightarrow[abc]{def}B\not=\cancel{x}\mathcal{L}\mathfrak{g}\vec{v}",
            r"\left\{\int_{-\infty}^\infty e^{-x^2}\,dx = \sqrt{\pi}\right\}",
        ] {
            assert!(draw(tex, true).is_some(), "{tex}");
        }
    }

    #[test]
    fn what_is_no_formula_is_not_drawn() {
        let long = "x".repeat(LONGEST + 1);
        let deep = [r"\sqrt{".repeat(500), "}".repeat(500)].concat();
        let endless = r"\def\a{\a\a}\a";
        for tex in [
            "",
            "  ",
            r"\",
            r"\frac{",
            r"\nonsense",
            "}",
            // No font here has these.
            "中文",
            "👍",
            r"\phantom{x}",
            r"\rule{1em}{99999em}",
            r"\hspace{9999em}x",
            r"\raisebox{-1e300em}{x}",
            &long,
            &deep,
            endless,
        ] {
            assert!(draw(tex, false).is_none(), "{tex}");
        }
    }
}
