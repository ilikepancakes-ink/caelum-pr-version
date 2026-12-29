// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The connection to the server: signing in, and what there is to do when a
//! stream starts, resumes or is lost.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use anyhow::Result;
use caelum_core::{
    AccountEvent, BackendContext, BackendEvent, MessageState, Protocol, StartMode, StoredAccount,
    secret_keys,
};
use tokio::sync::mpsc;
use tokio_xmpp::jid::{BareJid, Jid};
use tokio_xmpp::minidom::Element;
use tokio_xmpp::minidom::rxml::xml_ncname;
use tokio_xmpp::parsers::disco::DiscoItemsQuery;
use tokio_xmpp::parsers::iq::Iq;
use tokio_xmpp::parsers::roster::Roster;
use tokio_xmpp::parsers::sasl2::UserAgent;
use tokio_xmpp::parsers::stream_error::ReceivedStreamError;
use tokio_xmpp::parsers::{carbons, ns};
use tokio_xmpp::{Event, FastToken, Sasl2, Stanza};

use crate::catch_up::CatchUp;
use crate::connection::Connection;
use crate::connector::{Attempt, ReportingConnector};
use crate::uploads::UPLOAD_ITEMS;
use crate::{Session, connection, hibernate, set_tls_config};

/// Attempts to connect, which tokio-xmpp makes on its own.
pub(crate) struct Attempts {
    /// Those reported by [`ReportingConnector`].
    pub arriving: mpsc::UnboundedReceiver<Attempt>,
    /// Attempts started since the stream was last online.
    since_online: u32,
    /// Lost connections the user was told of while a stanza waited to be
    /// sent, whose events are yet to come.
    pub drops_told: u32,
    /// Whether the latest attempt already reported its own failure.
    last_failed: bool,
}

impl Attempts {
    pub fn new(arriving: mpsc::UnboundedReceiver<Attempt>) -> Self {
        Self {
            arriving,
            since_online: 0,
            drops_told: 0,
            last_failed: false,
        }
    }
}

/// What to tell the user when the connection dropped, or the server ended the
/// stream with an error. Without one, sign-in failures say it better.
pub(crate) fn connection_lost(
    error: Option<&ReceivedStreamError>,
    ever_online: bool,
) -> Option<BackendEvent> {
    let reason = match error {
        Some(error) => {
            log::warn!("xmpp: {error}");
            stream_error_reason(error)
        }
        None if ever_online => "connection lost; reconnecting".to_owned(),
        None => return None,
    };
    Some(BackendEvent::Disconnected(reason))
}

/// What to tell the user when the server ended the stream with an error.
pub(crate) fn stream_error_reason(error: &ReceivedStreamError) -> String {
    let error = &error.0;
    // The stream stays down: reconnecting would push the other connection
    // off in turn (see the patched tokio-xmpp).
    if error.condition == tokio_xmpp::parsers::stream_error::DefinedCondition::Conflict {
        return "another connection took over this session, perhaps Vireo running \
                elsewhere with the same data; restart Vireo to connect again"
            .into();
    }
    let text = error
        .get_best_text(vec!["en"])
        .map_or_else(|| error.condition.to_string(), |(_, text)| text.clone());
    format!("the server closed the connection ({text}); reconnecting")
}

pub(crate) fn connect(
    own: &BareJid,
    resource: &str,
    server: &str,
    password: &str,
    sasl2: SignIn,
    saved: Option<connection::SavedStream>,
) -> Result<(Connection, mpsc::UnboundedReceiver<Attempt>)> {
    set_tls_config();
    let (connector, attempts) = ReportingConnector::new(server)?;
    let jid = own.with_resource_str(resource)?;
    let told = connector.attempts();
    let sasl2 = Sasl2::new(
        sasl2.client,
        "Vireo".to_owned(),
        sasl2.may_bind,
        sasl2.token,
        Arc::new(move |token| {
            let _ = told.send(Attempt::Token(token.cloned()));
        }),
    );
    let client = Connection::new(jid.into(), password.to_owned(), sasl2, connector, saved);
    Ok((client, attempts))
}

/// What signing in with SASL2 (XEP-0388) takes besides the password.
pub(crate) struct SignIn {
    client: UserAgent,
    /// Whether to bind with Bind 2 (XEP-0386).
    may_bind: Arc<AtomicBool>,
    /// Used instead of the password (XEP-0484).
    token: Option<FastToken>,
}

pub(crate) fn sasl2(ctx: &BackendContext, catch_up: &CatchUp) -> SignIn {
    let client = Element::builder("user-agent", ns::SASL2)
        .attr(xml_ncname!("id").into(), hibernate::client_id(&ctx.account))
        .append(
            Element::builder("software", ns::SASL2)
                .append("Vireo")
                .build(),
        )
        .build();
    let token = match ctx.mode {
        StartMode::Restore => ctx.storage.secret(&ctx.account, secret_keys::XMPP_TOKEN),
        StartMode::Login(_) | StartMode::QrLogin(_) => None,
    };
    SignIn {
        client: UserAgent::try_from(client).expect("a user agent with an id"),
        may_bind: catch_up.may_bind(),
        token: token.and_then(|t| {
            let (mechanism, token) = t.split_once(' ')?;
            Some(FastToken {
                mechanism: mechanism.to_owned(),
                token: token.to_owned(),
            })
        }),
    }
}

impl Session {
    /// Turns connection attempts into sign-in failures or status text, since
    /// tokio-xmpp retries every failure silently. Returns `false` when the
    /// session must end.
    pub(crate) fn on_attempt(&mut self, attempt: Attempt) -> bool {
        let failure = match attempt {
            Attempt::Started => {
                self.attempts.since_online += 1;
                let previous_failed = std::mem::take(&mut self.attempts.last_failed);
                if self.attempts.since_online < 2 || previous_failed {
                    return true;
                }
                // The previous attempt connected but never went online: the
                // server refused authentication or resource binding.
                "the server did not accept the sign-in; check the JID and password".to_owned()
            }
            Attempt::Token(token) => {
                self.keep_token(token);
                return true;
            }
            Attempt::Failed(reason) => {
                self.attempts.last_failed = true;
                reason
            }
        };
        if !self.ever_online && matches!(self.ctx.mode, StartMode::Login(_)) {
            self.ctx.events.send(BackendEvent::LoginFailed(failure));
            return false;
        }
        self.ctx
            .events
            .send(BackendEvent::Status(format!("Retrying: {failure}")));
        true
    }

    /// Keeps the token to sign in with for the next run, or forgets it.
    pub(crate) fn keep_token(&self, token: Option<FastToken>) {
        let (storage, account) = (&self.ctx.storage, &self.ctx.account);
        let Some(FastToken { mechanism, token }) = token else {
            storage.delete_secret(account, secret_keys::XMPP_TOKEN);
            return;
        };
        let token = format!("{mechanism} {token}");
        if let Err(e) = storage.set_secret(account, secret_keys::XMPP_TOKEN, &token) {
            log::warn!("keeping the token to sign in with: {e:#}");
        }
    }

    /// Returns `false` when the session must end.
    pub(crate) async fn handle_event(&mut self, event: Event) -> Result<bool> {
        match event {
            Event::Online { resumed, .. } => {
                self.online = true;
                self.attempts.since_online = 0;
                self.attempts.last_failed = false;
                let reconnected = self.ever_online;
                if !self.ever_online {
                    self.ever_online = true;
                    self.on_first_login()?;
                    self.open_omemo();
                }
                self.ctx.events.send(BackendEvent::Status(String::new()));
                let saved = self.saved_session.take();
                if !resumed {
                    if reconnected {
                        self.forget_stream_state();
                    }
                    self.push_stream_started();
                    self.on_new_stream().await?;
                } else if let Some(saved) = saved {
                    // A stream an earlier run left to the server.
                    log::info!("resumed the session left to the server");
                    self.restore_session(saved);
                    self.push_stream_started();
                    self.catch_up.stream_started();
                    self.on_resumed_stream().await?;
                } else {
                    self.catch_up.stream_started();
                    self.catch_up().await?;
                }
                self.catch_up_open().await?;
            }
            // The connection dropped (see `Connection`). Sign-in failures
            // come from the connection attempts instead. The stream may
            // still resume, so its state is kept until a new one starts.
            Event::Disconnected(error) => {
                self.online = false;
                // A server may close the stream of an account it closed
                // instead of answering (XEP-0077 §3.2).
                if self.account.removing() {
                    self.account.removed = true;
                    return Ok(true);
                }
                if self.attempts.drops_told > 0 {
                    self.attempts.drops_told -= 1;
                    return Ok(true);
                }
                let error = match &error {
                    tokio_xmpp::Error::StreamError(error) => Some(error),
                    _ => None,
                };
                if let Some(event) = connection_lost(error, self.ever_online) {
                    self.ctx.events.send(event);
                }
            }
            Event::Stanza(Stanza::Message(message)) => self.on_message(message).await?,
            Event::Stanza(Stanza::Iq(iq)) => self.on_iq(iq).await?,
            Event::Stanza(Stanza::Presence(presence)) => self.on_presence(presence).await?,
        }
        Ok(true)
    }

    /// Forgets what a lost stream told us, before a new one starts in its
    /// place: rooms must be joined again, and contacts' presence and typing
    /// come anew. (A resumed stream keeps all of it: the server replays
    /// what was missed.)
    pub(crate) fn forget_stream_state(&mut self) {
        for room in self.rooms.values_mut() {
            room.joined = false;
            room.info_ready = false;
            room.occupants.clear();
            room.powers.clear();
            room.visitors.clear();
            room.ids.clear();
        }
        self.muc.bookmarks = None;
        self.answers.roster_ready = false;
        self.contacts.resources.clear();
        self.contacts.statuses.clear();
        let contacts: Vec<BareJid> = self.roster.keys().cloned().collect();
        for jid in contacts {
            self.update_contact(&jid);
        }
        for (jid, typing) in std::mem::take(&mut self.typing.theirs) {
            if !typing.is_empty() {
                self.send_typing(&jid);
            }
        }
        self.typing.sent.clear();
        self.stickers.stream_started();
        self.forget_pages();
        self.fail_unanswered();
    }

    /// Nobody answers for what was on its way as the stream was lost. If a
    /// message did arrive, its copy from the archive says so.
    pub(crate) fn fail_unanswered(&mut self) {
        let uploads = self
            .uploads
            .slots
            .drain()
            .map(|(_, u)| (u.id, u.conversation));
        let unsent = uploads.chain(self.pending.clone()).filter(|(id, to)| {
            let message = self.timelines.get(to, id);
            message.is_some_and(|m| m.state == MessageState::Sending)
        });
        for (id, to) in unsent.collect::<Vec<_>>() {
            self.pending.remove(&id);
            self.show_failed(&to, &id, Some("The connection was lost".to_owned()));
        }
    }

    pub(crate) fn on_first_login(&mut self) -> Result<()> {
        if let StartMode::Login(_) = self.ctx.mode {
            self.ctx.storage.set_secret(
                &self.ctx.account,
                secret_keys::XMPP_PASSWORD,
                &self.password,
            )?;
            self.ctx.storage.save_account(StoredAccount {
                id: self.ctx.account.clone(),
                protocol: Protocol::Xmpp,
                user_id: self.own.to_string(),
                server: self.server.clone(),
                needs_sign_in: false,
            })?;
        }
        self.ctx.events.send(BackendEvent::LoggedIn {
            user_id: self.own.to_string(),
        });
        // Vireo changes the password and closes the account itself.
        self.ctx.events.send(AccountEvent::AccountPage(None));
        Ok(())
    }

    /// Takes up the stream again with the password just changed, so that
    /// later reconnections sign in with it: the current stream is left to
    /// the server and resumed by a connection that knows the new password,
    /// or replaced by a new one where it cannot be resumed.
    pub(crate) fn reconnect_with_password(&mut self) -> Result<()> {
        let saved = self.client.resumption();
        let resource = hibernate::resource(&self.ctx.account);
        // The server takes back its tokens when the password changes.
        self.keep_token(None);
        let (client, attempts) = connect(
            &self.own,
            &resource,
            &self.server,
            &self.password,
            sasl2(&self.ctx, &self.catch_up),
            saved,
        )?;
        let old = std::mem::replace(&mut self.client, client);
        self.client
            .set_inactive(self.in_background || self.push.woken);
        self.attempts = Attempts::new(attempts);
        caelum_core::rt::spawn(old.hibernate());
        Ok(())
    }

    /// Session setup after a fresh (not resumed) stream: presence, roster,
    /// carbons, and rejoining rooms.
    pub(crate) async fn on_new_stream(&mut self) -> Result<()> {
        self.catch_up.stream_started();
        let presence = self.own_available();
        self.send(presence.into()).await?;
        self.send(
            Iq::from_get(
                "roster",
                Roster {
                    ver: None,
                    items: vec![],
                },
            )
            .into(),
        )
        .await?;
        self.send(Iq::from_set("carbons", carbons::Enable).into())
            .await?;
        self.discover_services().await?;
        self.ask_account_features().await?;
        self.blocking_stream_started().await?;
        self.rooms_stream_started().await?;
        self.mds_stream_started().await?;
        self.contact_notify_stream_started().await?;
        self.omemo_stream_started().await
    }

    /// Setup after resuming a stream an earlier run left, which keeps our
    /// presence, Message Carbons and rooms: learn the rest anew.
    pub(crate) async fn on_resumed_stream(&mut self) -> Result<()> {
        self.send(
            Iq::from_get(
                "roster",
                Roster {
                    ver: None,
                    items: vec![],
                },
            )
            .into(),
        )
        .await?;
        self.discover_services().await?;
        self.ask_account_features().await?;
        // Blocks made while this run was away came as pushes to no one.
        self.blocking_stream_started().await?;
        // Joins only rooms the session is not in, such as new bookmarks.
        self.rooms_stream_started().await?;
        let joined: Vec<BareJid> = self
            .rooms
            .iter()
            .filter(|(_, room)| room.joined)
            .map(|(jid, _)| jid.clone())
            .collect();
        for jid in joined {
            self.request_room_info(&jid).await?;
        }
        self.mds_stream_started().await?;
        self.contact_notify_stream_started().await?;
        self.omemo_stream_started().await
    }

    /// Looks for the server's services, such as HTTP File Upload and push.
    pub(crate) async fn discover_services(&mut self) -> Result<()> {
        // Look for an HTTP File Upload service: the server itself, or one
        // of its items (XEP-0363 §2).
        let domain = Jid::from(BareJid::from_parts(None, self.own.domain()));
        self.uploads.awaiting_items = true;
        self.send(
            Iq::from_get(
                UPLOAD_ITEMS,
                DiscoItemsQuery {
                    node: None,
                    rsm: None,
                },
            )
            .with_to(domain.clone())
            .into(),
        )
        .await?;
        self.probe_upload(domain).await
    }
}
