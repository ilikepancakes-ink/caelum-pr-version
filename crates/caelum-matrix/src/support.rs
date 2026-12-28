// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Whom to turn to about the user's server, as it says itself (MSC1929).
//! That takes no account, so it works for one the server locked too.

use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use caelum_core::{AccountEvent, ServerSupport, SupportContact, SupportRole};
use matrix_sdk::Client;
use matrix_sdk::ruma::{ServerName, UserId};
use serde_json::Value;

use crate::Session;

const PATH: &str = "/.well-known/matrix/support";

/// How many contacts are read.
const MOST: usize = 20;

impl Session {
    /// Answers `FindSupport`, where the server says anything.
    pub(crate) fn find_support(&self) {
        let Some(own) = self.client.user_id() else {
            return;
        };
        let server = own.server_name().to_owned();
        let client = self.client.clone();
        let events = self.ctx.events.clone();
        caelum_core::rt::spawn(async move {
            if let Some(support) = find(&client, &server).await {
                events.send(AccountEvent::Support(support));
            }
        });
    }
}

/// Asks at the server's name, where the specification has it, and else where
/// the homeserver is, as some answer only there.
async fn find(client: &Client, server: &ServerName) -> Option<ServerSupport> {
    let named = format!("https://{}{PATH}", server.host());
    let homeserver = client.homeserver().join(PATH).ok().map(String::from);
    let other = homeserver.filter(|url| *url != named);
    for url in std::iter::once(named).chain(other) {
        match ask(client, &url).await {
            Ok(answer) => {
                let support = read(server, &answer);
                if !support.is_empty() {
                    return Some(support);
                }
            }
            Err(e) => log::debug!("support contacts at {url}: {e:#}"),
        }
    }
    None
}

async fn ask(client: &Client, url: &str) -> Result<Value> {
    let response = client
        .http_client()
        .raw()
        .get(url)
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .context("asking")?;
    if !response.status().is_success() {
        bail!("the answer is {}", response.status());
    }
    Ok(serde_json::from_slice(&response.bytes().await?)?)
}

/// Reads what a server says, without what makes no sense: one mistake should
/// not hide the others.
fn read(server: &ServerName, answer: &Value) -> ServerSupport {
    let contacts = answer.get("contacts").and_then(Value::as_array);
    let page = answer.get("support_page").and_then(Value::as_str);
    ServerSupport {
        server: server.to_string(),
        contacts: contacts
            .into_iter()
            .flatten()
            .filter_map(contact)
            .take(MOST)
            .collect(),
        page: page.filter(|page| is_page(page)).map(ToOwned::to_owned),
    }
}

fn contact(contact: &Value) -> Option<SupportContact> {
    let text = |key: &str| contact.get(key).and_then(Value::as_str);
    let role = match text("role").unwrap_or_default() {
        "m.role.admin" => SupportRole::Admin,
        "m.role.security" => SupportRole::Security,
        // MSC4121 and MSC4265.
        "m.role.moderator" | "support.feline.msc4121.role.moderator" => SupportRole::Moderator,
        "m.role.dpo" | "org.matrix.msc4265.role.dpo" => SupportRole::DataProtection,
        _ => SupportRole::Other,
    };
    let address = text("matrix_id").filter(|id| UserId::parse(id).is_ok());
    let email = text("email_address").filter(|email| is_email(email));
    (address.is_some() || email.is_some()).then(|| SupportContact {
        role,
        address: address.map(ToOwned::to_owned),
        email: email.map(ToOwned::to_owned),
    })
}

/// Whether `text` is an email address that a `mailto:` link can have as it
/// is, so that it fills in nothing but whom the message is to.
fn is_email(text: &str) -> bool {
    let plain = |part: &str| {
        !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_alphanumeric() || ".-_+'".contains(c))
    };
    text.split_once('@')
        .is_some_and(|(name, server)| plain(name) && plain(server))
}

fn is_page(text: &str) -> bool {
    text.starts_with("https://") || text.starts_with("http://")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn read(answer: Value) -> ServerSupport {
        super::read(<&ServerName>::try_from("example.org").unwrap(), &answer)
    }

    #[test]
    fn a_server_names_whom_to_turn_to() {
        let support = read(json!({
            "contacts": [
                {
                    "matrix_id": "@admin:example.org",
                    "email_address": "admin@example.org",
                    "role": "m.role.admin",
                },
                { "email_address": "security@example.org", "role": "m.role.security" },
                { "matrix_id": "@mod:example.org", "role": "m.role.moderator" },
                { "matrix_id": "@it:example.org", "role": "org.example.printer" },
            ],
            "support_page": "https://example.org/support.html",
        }));
        assert_eq!(support.server, "example.org");
        assert_eq!(
            support.page.as_deref(),
            Some("https://example.org/support.html")
        );
        let contact = |role, address: Option<&str>, email: Option<&str>| SupportContact {
            role,
            address: address.map(Into::into),
            email: email.map(Into::into),
        };
        assert_eq!(
            support.contacts,
            [
                contact(
                    SupportRole::Admin,
                    Some("@admin:example.org"),
                    Some("admin@example.org")
                ),
                contact(SupportRole::Security, None, Some("security@example.org")),
                contact(SupportRole::Moderator, Some("@mod:example.org"), None),
                contact(SupportRole::Other, Some("@it:example.org"), None),
            ]
        );
    }

    #[test]
    fn what_makes_no_sense_is_left_out() {
        let support = read(json!({
            "contacts": [
                "admin@example.org",
                { "role": "m.role.admin" },
                { "matrix_id": "admin", "email_address": "nobody" },
                { "email_address": "a@example.org?bcc=b@example.org" },
                { "matrix_id": "@admin:example.org", "email_address": 5 },
            ],
            "support_page": "javascript:alert(1)",
        }));
        assert_eq!(support.page, None);
        assert_eq!(support.contacts.len(), 1);
        assert_eq!(support.contacts[0].role, SupportRole::Other);
        assert_eq!(support.contacts[0].email, None);
        for nothing in [
            json!({}),
            json!([]),
            json!({ "contacts": {}, "support_page": 1 }),
        ] {
            assert!(read(nothing).is_empty());
        }
    }
}
