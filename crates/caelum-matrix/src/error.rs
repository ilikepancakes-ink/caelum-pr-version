// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Turning matrix-sdk's errors into `anyhow` ones.
//!
//! In the browser matrix-sdk's errors are neither `Send` nor `Sync`, as its
//! futures stay on the browser's one thread, while `anyhow::Error` must be
//! both. [`SdkResult::into_anyhow`] converts either way: as `?` would on
//! native platforms, and through a wrapper in the browser.
//!
//! And saying what errors mean to the user, who can do something about some.

use caelum_core::Standing;
use matrix_sdk::QueueWedgeError;

/// Converts a result's error into an `anyhow::Error`, whatever threads it
/// may go to.
pub trait SdkResult<T> {
    fn into_anyhow(self) -> anyhow::Result<T>;
}

#[cfg(not(target_family = "wasm"))]
impl<T, E> SdkResult<T> for Result<T, E>
where
    E: std::error::Error + Send + Sync + 'static,
{
    fn into_anyhow(self) -> anyhow::Result<T> {
        Ok(self?)
    }
}

#[cfg(target_family = "wasm")]
impl<T, E> SdkResult<T> for Result<T, E>
where
    E: std::error::Error + 'static,
{
    fn into_anyhow(self) -> anyhow::Result<T> {
        self.map_err(|e| anyhow::Error::new(Local(Box::new(e))))
    }
}

/// An error of the browser's one thread.
#[cfg(target_family = "wasm")]
struct Local(Box<dyn std::error::Error>);

// The browser build has no threads (see the check below), so nothing is
// ever sent or shared between them.
#[cfg(target_family = "wasm")]
#[cfg(not(target_feature = "atomics"))]
unsafe impl Send for Local {}
#[cfg(target_family = "wasm")]
#[cfg(not(target_feature = "atomics"))]
unsafe impl Sync for Local {}

#[cfg(all(target_family = "wasm", target_feature = "atomics"))]
compile_error!("caelum-matrix assumes a single-threaded browser build");

#[cfg(target_family = "wasm")]
impl std::fmt::Debug for Local {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(&self.0, f)
    }
}

#[cfg(target_family = "wasm")]
impl std::fmt::Display for Local {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(&self.0, f)
    }
}

#[cfg(target_family = "wasm")]
impl std::error::Error for Local {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.0.source()
    }
}

/// What an error says about what the server lets the account do. It goes by
/// the error's text, as that is all there is of an error that was kept with an
/// unsent message, or that went through the browser's wrapper.
pub fn standing(error: &impl std::fmt::Display) -> Standing {
    // As a whole, with what led to it.
    let text = format!("{error:#}");
    match () {
        // MSC3939.
        () if text.contains("M_USER_LOCKED") => Standing::Locked,
        // MSC3823.
        () if text.contains("M_USER_SUSPENDED") => Standing::Suspended,
        () => Standing::Good,
    }
}

/// What the user is told of an error.
pub fn explain(error: &anyhow::Error) -> String {
    let text = format!("{error:#}");
    match refused(standing(error)) {
        Some(why) => why.to_owned(),
        None if text.contains("M_CANNOT_LEAVE_SERVER_NOTICE_ROOM") => {
            "Your server sends you its notices here, and does not let you leave.".to_owned()
        }
        None => worded(&text),
    }
}

/// An error in plain words, with what led to it, for a sentence that already
/// says what failed.
pub fn plain(error: &impl std::fmt::Display) -> String {
    worded(&format!("{error:#}"))
}

/// Why something failed, in plain words, and without what led to it where
/// the reason is one the user knows.
pub fn cause(error: &impl std::fmt::Display) -> String {
    let text = format!("{error:#}");
    match known(&text) {
        Some((_, why)) => why,
        None => text,
    }
}

/// `text` with what the server answered, or that it did not, in plain words.
fn worded(text: &str) -> String {
    match known(text) {
        Some((before, why)) => format!("{before}{why}"),
        None => text.to_owned(),
    }
}

/// The failed request an error's text ends with, in plain words, and the text
/// before it. It goes by the text, as [`standing`] does.
fn known(text: &str) -> Option<(&str, String)> {
    if let Some((before, status, code, said)) = answer(text) {
        let before = before
            .strip_suffix("the server returned an error: ")
            .unwrap_or(before);
        return Some((before, meaning(status, code, said)));
    }
    let (before, why) = text.split_once("error sending request")?;
    // The interface words what browsers say.
    if why.contains("JsValue(") {
        return None;
    }
    let why = match why.contains("certificate") {
        true => "the server's certificate is not valid",
        false => "the server cannot be reached",
    };
    Some((before, why.to_owned()))
}

/// What a server answered, as ruma writes it: `[403 / M_FORBIDDEN] text`, or
/// `[502] body` where it is not Matrix's. With what stands before it.
fn answer(text: &str) -> Option<(&str, u16, &str, &str)> {
    text.match_indices('[').find_map(|(at, _)| {
        let (head, said) = text[at + 1..].split_once(']')?;
        let (status, code) = head.split_once(" / ").unwrap_or((head, ""));
        let status = Some(status).filter(|s| s.len() == 3)?.parse().ok()?;
        Some((&text[..at], status, code, said.trim()))
    })
}

/// What an answer means to the user.
fn meaning(status: u16, code: &str, said: &str) -> String {
    let known = match code {
        "M_LIMIT_EXCEEDED" => "too many requests for now; wait a moment and try again",
        "M_TOO_LARGE" => "it is larger than the server accepts",
        "M_UNKNOWN_TOKEN" | "M_MISSING_TOKEN" => "you are signed out",
        "M_UNRECOGNIZED" => "the server does not support this",
        "M_USER_IN_USE" | "M_ROOM_IN_USE" => "that address is taken already",
        // The server's own words say more, where it has some.
        "M_FORBIDDEN" if said.is_empty() => "the server does not allow it",
        "M_NOT_FOUND" if said.is_empty() => "the server cannot find it",
        // Another program's, in front of the server.
        "" if status >= 500 => "the server has a problem; try again later",
        "" if status == 404 => "the server does not support this",
        "" if status == 413 => "it is larger than the server accepts",
        "" if status == 429 => "too many requests for now; wait a moment and try again",
        "" => return format!("the server refused it ({status})"),
        _ if said.is_empty() => return format!("the server refused it ({code})"),
        _ => return format!("the server says “{}”", said.trim_end_matches('.')),
    };
    known.to_owned()
}

/// Why the server refuses an account of this standing.
fn refused(standing: Standing) -> Option<&'static str> {
    match standing {
        Standing::Good => None,
        Standing::Suspended => Some(
            "Your server suspended this account. Its administrators can lift that; until then \
             you can only read.",
        ),
        Standing::Locked => {
            Some("Your server locked this account. Its administrators can unlock it.")
        }
    }
}

/// Why a message was not sent and what to do about it, where that is known.
pub fn unsent(error: &matrix_sdk::Error) -> Option<String> {
    let text = match QueueWedgeError::from(error) {
        QueueWedgeError::IdentityViolations { users } => {
            let people: Vec<&str> = users.iter().map(|user| user.as_str()).collect();
            let people = people.join(", ");
            format!(
                "The identity of someone you verified changed: {people}. Verify them again, or \
                 withdraw their verification, then try again."
            )
        }
        QueueWedgeError::CrossVerificationRequired => {
            "This device is not verified, and only verified ones may read your messages. Verify \
             it, then try again."
                .to_owned()
        }
        QueueWedgeError::InsecureDevices { .. } => {
            "Someone here uses a device they have not verified.".to_owned()
        }
        QueueWedgeError::MissingMediaContent => "The file is no longer there.".to_owned(),
        QueueWedgeError::GenericApiError { msg } => refused(standing(&msg))?.to_owned(),
        QueueWedgeError::ExpiredAccessToken | QueueWedgeError::InvalidMimeType { .. } => {
            return None;
        }
    };
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_not_sent_says_what_to_do_about_it() {
        let unsent = |error| unsent(&matrix_sdk::Error::SendQueueWedgeError(Box::new(error)));
        let users = vec![matrix_sdk::ruma::owned_user_id!("@ann:example.org")];
        let text = unsent(QueueWedgeError::IdentityViolations { users }).unwrap();
        assert!(text.contains("@ann:example.org"), "{text}");
        assert!(unsent(QueueWedgeError::CrossVerificationRequired).is_some());
        // What an unknown error says is for the log.
        let msg = "M_UNKNOWN".to_owned();
        assert_eq!(unsent(QueueWedgeError::GenericApiError { msg }), None);
        let msg = "[403 / M_USER_SUSPENDED] no".to_owned();
        let text = unsent(QueueWedgeError::GenericApiError { msg }).unwrap();
        assert!(text.contains("suspended"), "{text}");
    }

    #[test]
    fn what_the_server_lets_an_account_do_shows_in_its_errors() {
        let refused = anyhow::anyhow!("[401 / M_USER_LOCKED] This account has been locked");
        assert_eq!(standing(&refused), Standing::Locked);
        let refused = refused.context("setting your name");
        assert_eq!(standing(&refused), Standing::Locked);
        assert!(explain(&refused).contains("locked this account"));
        let notices = anyhow::anyhow!("[403 / M_CANNOT_LEAVE_SERVER_NOTICE_ROOM] no");
        assert!(explain(&notices).contains("notices"));
        let other = anyhow::anyhow!("[403 / M_FORBIDDEN] no").context("setting your name");
        assert_eq!(standing(&other), Standing::Good);
        assert_eq!(explain(&other), "setting your name: the server says “no”");
    }

    #[test]
    fn what_a_server_answers_is_told_in_plain_words() {
        let told = |text: &str| plain(&anyhow::anyhow!(text.to_owned()));
        assert_eq!(
            told("the server returned an error: [403 / M_FORBIDDEN] You cannot invite [staff]."),
            "the server says “You cannot invite [staff]”"
        );
        assert_eq!(told("[403 / M_FORBIDDEN] "), "the server does not allow it");
        assert_eq!(
            told("Room `[1]`: [413 / M_TOO_LARGE] Upload request body is too large"),
            "Room `[1]`: it is larger than the server accepts"
        );
        assert_eq!(
            told("[502] <non-json bytes>"),
            "the server has a problem; try again later"
        );
        assert_eq!(
            told("[400 / M_BAD_JSON] "),
            "the server refused it (M_BAD_JSON)"
        );
        // What is no answer stays as it is.
        assert_eq!(told("the room [v6::1] is gone"), "the room [v6::1] is gone");
    }

    #[test]
    fn a_server_out_of_reach_is_told_without_its_address() {
        let sending = "error sending request for url (https://example.org/x?token=1)";
        let error = anyhow::anyhow!("{sending}: client error (Connect): tcp connect error")
            .context("setting your name");
        assert_eq!(
            explain(&error),
            "setting your name: the server cannot be reached"
        );
        assert_eq!(cause(&error), "the server cannot be reached");
        let error = anyhow::anyhow!("{sending}: invalid peer certificate: Expired");
        assert_eq!(plain(&error), "the server's certificate is not valid");
        // The interface knows better what a browser means.
        let error = anyhow::anyhow!("error sending request: JsValue(TypeError: Failed to fetch)");
        assert_eq!(plain(&error), format!("{error}"));
    }
}
