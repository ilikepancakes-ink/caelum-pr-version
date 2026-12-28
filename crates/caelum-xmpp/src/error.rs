// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! What the errors of servers, rooms and people mean to the user.

use tokio_xmpp::parsers::stanza_error::{DefinedCondition, StanzaError};

/// What an error says, for the user: the words that came with it, or else
/// what its condition means (RFC 6120 §8.3.3).
pub(crate) fn reason(error: &StanzaError) -> String {
    match error.texts.values().find(|text| !text.trim().is_empty()) {
        Some(text) => text.clone(),
        None => meaning(&error.defined_condition).to_owned(),
    }
}

fn meaning(condition: &DefinedCondition) -> &'static str {
    match condition {
        DefinedCondition::Conflict => "that is taken already",
        DefinedCondition::FeatureNotImplemented | DefinedCondition::ServiceUnavailable => {
            "that is not supported there"
        }
        DefinedCondition::Forbidden
        | DefinedCondition::NotAllowed
        | DefinedCondition::NotAuthorized => "you are not allowed to do that",
        DefinedCondition::Gone { .. } | DefinedCondition::Redirect { .. } => "it has moved",
        DefinedCondition::InternalServerError => "the server has a problem; try again later",
        DefinedCondition::ItemNotFound => "it is not there",
        DefinedCondition::JidMalformed => "that is not a valid address",
        DefinedCondition::NotAcceptable => "the server does not accept it",
        DefinedCondition::PolicyViolation => "it is against the server's rules",
        DefinedCondition::RecipientUnavailable => "they are not online",
        DefinedCondition::RegistrationRequired => "only members may do that",
        DefinedCondition::RemoteServerNotFound => "the server there cannot be found",
        DefinedCondition::RemoteServerTimeout => "the server there does not answer",
        DefinedCondition::ResourceConstraint => "the server is too busy; try again later",
        DefinedCondition::SubscriptionRequired => "they have not accepted you as a contact",
        DefinedCondition::BadRequest
        | DefinedCondition::UndefinedCondition
        | DefinedCondition::UnexpectedRequest => "the server did not say why",
    }
}

#[cfg(test)]
mod tests {
    use tokio_xmpp::parsers::stanza_error::ErrorType;

    use super::*;

    #[test]
    fn an_error_says_its_own_words_or_what_it_means() {
        let error = |text| {
            StanzaError::new(
                ErrorType::Cancel,
                DefinedCondition::ItemNotFound,
                "en",
                text,
            )
        };
        assert_eq!(reason(&error("No such node")), "No such node");
        assert_eq!(reason(&error("")), "it is not there");
        let mut silent = error("");
        silent.texts.clear();
        assert_eq!(reason(&silent), "it is not there");
    }
}
