// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Text that XML can carry. It has no way to write most control characters
//! (XML 1.0 §2.2), as in text copied from a terminal, so they are left out.
//! The patched tokio-xmpp does so for all it sends; here it is done for what
//! is encrypted, and for what shows of the user's own messages.

use tokio_xmpp::minidom::Element;

fn is_forbidden(c: char) -> bool {
    matches!(c, '\0'..='\x1f' | '\u{fffe}' | '\u{ffff}') && !matches!(c, '\t' | '\n' | '\r')
}

/// Leaves out of `text` what XML cannot carry.
pub fn clean(text: &mut String) {
    text.retain(|c| !is_forbidden(c));
}

/// Leaves out of `element` what XML cannot carry. Writing it as a string
/// panics otherwise.
pub fn clean_element(element: &mut Element) {
    element.attrs_mut().iter_mut().for_each(|(_, v)| clean(v));
    element.texts_mut().for_each(clean);
    element.children_mut().for_each(clean_element);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_xml_forbids_is_left_out() {
        for c in '\0'..=char::MAX {
            let mut text = c.to_string();
            let allowed = tokio_xmpp::minidom::rxml::strings::validate_cdata(&text).is_ok();
            clean(&mut text);
            assert_eq!(!text.is_empty(), allowed, "{c:?}");
        }
    }
}
