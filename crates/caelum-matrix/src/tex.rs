// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Formulas in what the user writes ([MSC2191]): `$x^2$` among words, and
//! `$$x^2$$` on a line of its own.
//!
//! TeX is full of what Markdown takes for its own, such as `_` and `\\`. So
//! the formulas are taken out before the text is read as Markdown, with a
//! character in the place of each, and put into the HTML that comes of it.
//!
//! [MSC2191]: https://github.com/matrix-org/matrix-spec-proposals/pull/2191

use matrix_sdk::ruma::events::room::message::{
    FormattedBody, MessageFormat, TextMessageEventContent,
};
use pulldown_cmark::{Event, Options, Parser};

use crate::html::escape;

/// What someone wrote, with its formulas taken out.
pub struct Written {
    /// The text with one `stand_in` for each formula.
    text: String,
    formulas: Vec<Formula>,
    stand_in: char,
}

struct Formula {
    /// As written, with its dollar signs.
    source: String,
    tex: String,
    own_line: bool,
}

impl Written {
    pub fn new(text: String) -> Self {
        // One that means nothing to anybody, and that is not there yet.
        let stand_in = ('\u{e000}'..='\u{f8ff}').find(|c| !text.contains(*c));
        let (Some(stand_in), true) = (stand_in, text.contains('$')) else {
            return Self {
                text,
                formulas: Vec::new(),
                stand_in: '\0',
            };
        };
        // As ruma reads Markdown, or this would take code for formulas.
        let options = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_MATH;
        let mut formulas = Vec::new();
        let mut left = String::new();
        let mut at = 0;
        for (event, range) in Parser::new_ext(&text, options).into_offset_iter() {
            let (tex, own_line) = match event {
                Event::InlineMath(tex) => (tex, false),
                Event::DisplayMath(tex) => (tex, true),
                _ => continue,
            };
            if range.start < at
                || !(own_line || is_formula(&text[..range.start], &tex, &text[range.end..]))
                || crate::math::draw(&tex, own_line).is_none()
            {
                continue;
            }
            left.push_str(&text[at..range.start]);
            left.push(stand_in);
            at = range.end;
            formulas.push(Formula {
                source: text[range].to_owned(),
                tex: tex.trim().to_owned(),
                own_line,
            });
        }
        left.push_str(&text[at..]);
        Self {
            text: left,
            formulas,
            stand_in,
        }
    }

    /// The text to read as Markdown.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Puts the formulas into `message`, which was made of [`Self::text`]:
    /// as written into its text, and to be drawn into its HTML.
    pub fn restore(&self, message: &mut TextMessageEventContent) {
        if self.formulas.is_empty() {
            return;
        }
        let html = match message.formatted.take() {
            Some(formatted) if formatted.format == MessageFormat::Html => formatted.body,
            _ => escape(&message.body).replace('\n', "<br>"),
        };
        message.formatted = Some(FormattedBody::html(self.in_html(&html)));
        message.body = self.as_written(&message.body);
    }

    fn in_html(&self, html: &str) -> String {
        // One that has a paragraph for itself needs none.
        let alone = format!("<p>{}</p>", self.stand_in);
        let mut formulas = self.formulas.iter();
        let mut out = String::new();
        let mut rest = html;
        while let Some(at) = rest.find(self.stand_in) {
            let Some(formula) = formulas.next() else {
                break;
            };
            let after = at + self.stand_in.len_utf8();
            let paragraph = at.checked_sub("<p>".len());
            let (from, to) = match paragraph {
                Some(from) if formula.own_line && rest[from..].starts_with(&alone) => {
                    (from, from + alone.len())
                }
                _ => (at, after),
            };
            out.push_str(&rest[..from]);
            // In a tag it is part of an attribute, such as what an image
            // shows.
            let in_tag = out.rfind('<') > out.rfind('>');
            match in_tag {
                true => out.push_str(&escape(&formula.source)),
                false => out.push_str(&formula.html()),
            }
            rest = &rest[to..];
        }
        out.push_str(rest);
        out
    }

    fn as_written(&self, text: &str) -> String {
        let mut formulas = self.formulas.iter();
        let mut out = String::new();
        for c in text.chars() {
            match (c == self.stand_in).then(|| formulas.next()).flatten() {
                Some(formula) => out.push_str(&formula.source),
                None => out.push(c),
            }
        }
        out
    }
}

impl Formula {
    /// With the TeX for clients that draw no formulas.
    fn html(&self) -> String {
        let name = if self.own_line { "div" } else { "span" };
        let tex = escape(&self.tex);
        format!("<{name} data-mx-maths=\"{tex}\"><code>{tex}</code></{name}>")
    }
}

/// Whether `tex` between single dollar signs is a formula, rather than what
/// is between two prices or names of variables: `$5 or 6$`, `$HOME/$USER`.
fn is_formula(before: &str, tex: &str, after: &str) -> bool {
    let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '$');
    if word(before.chars().next_back()) || word(after.chars().next()) || tex.contains('\n') {
        return false;
    }
    let words = tex.contains(char::is_whitespace)
        && !tex.contains(['\\', '^', '_', '=', '+', '-', '*', '/', '<', '>', '|'])
        && tex
            .split(|c: char| !c.is_alphabetic())
            .any(|word| word.chars().count() > 1);
    !words
}

#[cfg(test)]
mod tests {
    use super::*;

    fn html(text: &str) -> Option<String> {
        let written = Written::new(text.to_owned());
        let mut message = TextMessageEventContent::markdown(written.text());
        written.restore(&mut message);
        assert_eq!(message.body, text);
        message.formatted.map(|formatted| formatted.body)
    }

    #[test]
    fn formulas_go_among_words_or_on_a_line_of_their_own() {
        assert_eq!(
            html("so $a_1 < b_1$ & *done*").unwrap(),
            "so <span data-mx-maths=\"a_1 &lt; b_1\"><code>a_1 &lt; b_1</code></span> &amp; \
             <em>done</em>"
        );
        // The rest needs no Markdown for the formula to be drawn.
        assert_eq!(
            html("$x$ < 1").unwrap(),
            "<span data-mx-maths=\"x\"><code>x</code></span> &lt; 1"
        );
        let own_line = html("So:\n\n$$\\begin{matrix}a\\\\b\\end{matrix}$$\n\nwith $a$").unwrap();
        let tex = "\\begin{matrix}a\\\\b\\end{matrix}";
        assert_eq!(
            own_line.replace('\n', ""),
            format!(
                "<p>So:</p><div data-mx-maths=\"{tex}\"><code>{tex}</code></div>\
                 <p>with <span data-mx-maths=\"a\"><code>a</code></span></p>"
            )
        );
        assert_eq!(
            html("$$\nx = 1\n$$").unwrap(),
            "<div data-mx-maths=\"x = 1\"><code>x = 1</code></div>"
        );
    }

    #[test]
    fn what_is_no_formula_stays_as_written() {
        for text in [
            "it is $20,000 or $30,000",
            "$5 and 6$",
            "$HOME/$USER",
            "US$5 to US$6",
            "a $ b $ c",
            "\\$x\\$",
            "$",
            "$$",
            // It cannot be drawn.
            "$\\frac{$",
        ] {
            let html = html(text).unwrap_or_default();
            assert!(!html.contains("data-mx-maths"), "{text}: {html}");
        }
        assert_eq!(html("`$x$`").unwrap(), "<code>$x$</code>");
        assert!(!html("```\n$x$\n```").unwrap().contains("maths"));
    }

    #[test]
    fn what_a_formula_means_by_marks_is_its_own() {
        for tex in ["a*b*c", "\\|v\\|", "||v||", "x_1 + y_1", "\\{a, b\\}", "ab"] {
            assert_eq!(
                html(&format!("${tex}$")).unwrap(),
                format!("<span data-mx-maths=\"{tex}\"><code>{tex}</code></span>")
            );
        }
        // In a picture's description there is nothing to draw.
        let picture = html("![$x$](https://example.org/x.png) and $y$").unwrap();
        assert!(picture.contains("alt=\"$x$\""), "{picture}");
        assert!(picture.contains("data-mx-maths=\"y\""), "{picture}");
    }
}
