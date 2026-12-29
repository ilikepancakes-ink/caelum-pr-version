// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The user's contacts: the roster (RFC 6121 §2), whom they let see their
//! presence, and who is there.

use std::collections::{HashMap, HashSet};

use anyhow::{Result, anyhow};
use caelum_core::{
    ContactStatus, Conversation, ConversationId, ConversationKind, Presence as Availability,
    RoomEvent,
};
use tokio_xmpp::jid::{BareJid, FullJid};
use tokio_xmpp::parsers::iq::Iq;
use tokio_xmpp::parsers::presence::{Presence, Type as PresenceType};
use tokio_xmpp::parsers::roster::{Ask, Item as RosterItem, Roster, Subscription};

use crate::{Session, availability, pm, presence};

/// What the user and their contacts let each other see.
#[derive(Default)]
pub(crate) struct ContactSession {
    /// Roster subscription of each contact.
    pub subscriptions: HashMap<BareJid, Subscription>,
    /// How the user listed each contact, kept when changing part of it.
    pub listed: HashMap<BareJid, Listed>,
    /// Contacts we asked to see the presence of, who have not answered.
    pub asking: HashSet<BareJid>,
    /// Who asked to see our presence and waits for the user's answer. The
    /// server delivers these again with every new stream until answered.
    pub requests: HashSet<BareJid>,
    /// The available resources of each contact, with their availability.
    pub resources: HashMap<BareJid, HashMap<String, Availability>>,
    /// The status messages of contacts' resources that give one.
    pub statuses: HashMap<BareJid, HashMap<String, String>>,
}

impl ContactSession {
    /// Someone is no longer a contact.
    pub(crate) fn forget(&mut self, jid: &BareJid) {
        self.subscriptions.remove(jid);
        self.listed.remove(jid);
        self.asking.remove(jid);
    }
}

/// How the user listed a contact, as the roster keeps it.
#[derive(Clone, Default)]
pub(crate) struct Listed {
    pub name: Option<String>,
    pub groups: Vec<tokio_xmpp::parsers::roster::Group>,
}

impl Session {
    pub(crate) fn contact_name(&self, jid: &BareJid) -> String {
        self.roster
            .get(jid)
            .map(|c| c.name.clone())
            .unwrap_or_else(|| self.name_of(jid))
    }

    /// Whether the contact may see our presence. Typing notifications,
    /// receipts and markers reveal that we are online, so only such
    /// contacts get them (XEP-0184 §8).
    pub(crate) fn shares_presence(&self, jid: &BareJid) -> bool {
        matches!(
            self.contacts.subscriptions.get(jid),
            Some(Subscription::From | Subscription::Both)
        )
    }

    /// A contact's availability: the most available of their resources, or
    /// offline when we are subscribed but none is online.
    pub(crate) fn availability(&self, jid: &BareJid) -> Option<Availability> {
        let online = self
            .contacts
            .resources
            .get(jid)
            .and_then(|resources| resources.values().max().copied());
        let subscribed = matches!(
            self.contacts.subscriptions.get(jid),
            Some(Subscription::To | Subscription::Both)
        );
        online.or(subscribed.then_some(Availability::Offline))
    }

    /// Whether the user added a contact, asked to, or neither.
    pub(crate) fn contact_status(&self, jid: &BareJid) -> ContactStatus {
        match self.contacts.subscriptions.get(jid) {
            Some(Subscription::To | Subscription::Both) => ContactStatus::Added,
            _ if self.contacts.asking.contains(jid) => ContactStatus::Requested,
            _ => ContactStatus::NotAdded,
        }
    }

    /// A new one-to-one conversation with what we know of the contact.
    pub(crate) fn direct_conversation(&self, jid: &BareJid, name: &str) -> Conversation {
        if let Some(occupant) = pm::occupant(jid) {
            // Not a contact: nothing to add or ask, nor presence to share.
            let mut conversation = Conversation::new(
                jid.as_str(),
                self.private_chat_name(&occupant),
                ConversationKind::Direct,
            );
            conversation.notify = self.notify_level(jid);
            return conversation;
        }
        let mut conversation = Conversation::new(jid.as_str(), name, ConversationKind::Direct);
        conversation.presence = self.availability(jid);
        conversation.status = self.contact_status_text(jid);
        conversation.contact = Some(self.contact_status(jid));
        conversation.contact_request = self.contacts.requests.contains(jid);
        conversation.encrypted = self.encryption_enabled(jid);
        conversation.notify = self.notify_level(jid);
        conversation.avatar = self.avatar_of(jid);
        if let Some(listed) = self.contacts.listed.get(jid) {
            conversation.tags = listed.groups.iter().map(|g| g.0.clone()).collect();
        }
        conversation
    }

    /// Recomputes a one-to-one conversation's presence and contact state,
    /// and reports a change.
    pub(crate) fn update_contact(&mut self, jid: &BareJid) {
        if pm::occupant(jid).is_some() {
            return;
        }
        let presence = self.availability(jid);
        let status = self.contact_status_text(jid);
        let contact = Some(self.contact_status(jid));
        let request = self.contacts.requests.contains(jid);
        if let Some(entry) = self.roster.get_mut(jid)
            && (
                entry.presence,
                &entry.status,
                entry.contact,
                entry.contact_request,
            ) != (presence, &status, contact, request)
        {
            entry.presence = presence;
            entry.status = status;
            entry.contact = contact;
            entry.contact_request = request;
            self.ctx
                .events
                .send(RoomEvent::ConversationUpserted(entry.clone()));
        }
    }

    pub(crate) fn set_roster(&mut self, roster: Roster, full: bool) {
        if full {
            // Those removed on another device meanwhile.
            let listed: HashSet<&BareJid> = roster.items.iter().map(|item| &item.jid).collect();
            let gone: Vec<BareJid> = self
                .contacts
                .subscriptions
                .keys()
                .filter(|jid| !listed.contains(jid))
                .cloned()
                .collect();
            for jid in gone {
                self.roster.remove(&jid);
                self.contacts.forget(&jid);
            }
        }
        for item in roster.items {
            if item.subscription == Subscription::Remove {
                self.roster.remove(&item.jid);
                self.contacts.forget(&item.jid);
                self.ctx
                    .events
                    .send(RoomEvent::ConversationRemoved(ConversationId(
                        item.jid.to_string(),
                    )));
                continue;
            }
            let sees = matches!(item.subscription, Subscription::To | Subscription::Both);
            let before = self
                .contacts
                .subscriptions
                .insert(item.jid.clone(), item.subscription.clone());
            if !full && sees && before.is_some_and(|before| before != item.subscription) {
                self.nicks.unnamed.push(item.jid.clone());
            }
            let listed = Listed {
                name: item.name.filter(|name| !name.trim().is_empty()),
                groups: item.groups,
            };
            self.contacts.listed.insert(item.jid.clone(), listed);
            let name = self.name_of(&item.jid);
            if item.ask == Ask::Subscribe {
                self.contacts.asking.insert(item.jid.clone());
            } else {
                self.contacts.asking.remove(&item.jid);
            }
            let fresh = self.direct_conversation(&item.jid, &name);
            let entry = self.roster.entry(item.jid.clone()).or_insert(fresh.clone());
            entry.name = name;
            entry.presence = fresh.presence;
            entry.encrypted = fresh.encrypted;
            entry.contact = fresh.contact;
            entry.contact_request = fresh.contact_request;
            entry.avatar = fresh.avatar;
            entry.tags = fresh.tags;
            if !full {
                self.ctx
                    .events
                    .send(RoomEvent::ConversationUpserted(entry.clone()));
            }
            self.send_details(&item.jid);
        }
        if full {
            self.publish_conversations();
        }
    }

    pub(crate) async fn on_presence(&mut self, presence: Presence) -> Result<()> {
        let Some(from) = presence.from.clone() else {
            return Ok(());
        };
        let bare = from.to_bare();
        if self.rooms.contains_key(&bare) {
            return self.on_room_presence(from, bare, presence).await;
        }
        if presence.type_ == PresenceType::None {
            self.on_vcard_update(&bare, &presence);
        }
        if bare == self.own {
            return self.own_photo_named(&presence).await;
        }
        match presence.type_ {
            PresenceType::Subscribe => {
                self.on_request_name(&bare, &presence);
                return self.on_contact_request(bare).await;
            }
            // They withdrew a request the user has not answered.
            PresenceType::Unsubscribe => {
                if self.contacts.requests.remove(&bare) {
                    self.update_contact(&bare);
                }
                return Ok(());
            }
            _ => {}
        }
        let resource = from.resource().map(|r| r.to_string());
        let resources = self.contacts.resources.entry(bare.clone()).or_default();
        let statuses = self.contacts.statuses.entry(bare.clone()).or_default();
        let status = presence::status_of(&presence);
        match (presence.type_, resource) {
            (PresenceType::None, Some(resource)) => {
                resources.insert(resource.clone(), availability(presence.show.as_ref()));
                match status {
                    Some(status) => statuses.insert(resource, status),
                    None => statuses.remove(&resource),
                };
            }
            (PresenceType::Unavailable, Some(resource)) => {
                resources.remove(&resource);
                statuses.remove(&resource);
            }
            // Unavailable from the bare JID: every resource is gone.
            (PresenceType::Unavailable, None) => {
                resources.clear();
                statuses.clear();
            }
            // Subscription answers change the roster, which the server
            // pushes.
            _ => return Ok(()),
        }
        if resources.is_empty() {
            // Nobody left to finish typing.
            let name = self.contact_name(&bare);
            self.set_typing(&bare, name, false);
        }
        self.update_contact(&bare);
        Ok(())
    }

    /// Someone asked to see our presence (RFC 6121 §3.1.3).
    pub(crate) async fn on_contact_request(&mut self, jid: BareJid) -> Result<()> {
        // Someone the user added, or asked to add, is expected to ask back,
        // and one who sees our presence already has the user's consent.
        if self.contact_status(&jid) != ContactStatus::NotAdded || self.shares_presence(&jid) {
            return self.send(Presence::subscribed().with_to(jid).into()).await;
        }
        let new = self.contacts.requests.insert(jid.clone());
        if self.roster.contains_key(&jid) {
            self.update_contact(&jid);
        } else {
            let conversation = self.direct_conversation(&jid, &self.name_of(&jid));
            self.roster.insert(jid.clone(), conversation.clone());
            self.ctx
                .events
                .send(RoomEvent::ConversationUpserted(conversation));
        }
        if new {
            self.notify_contact_request(&jid).await?;
        }
        Ok(())
    }

    /// Adds a contact to the roster and asks to see their presence.
    pub(crate) async fn add_contact(&mut self, address: &str) -> Result<()> {
        // A room's occupant, from its members list: a private chat.
        if let Ok(occupant) = FullJid::new(address.trim())
            && self.rooms.contains_key(&occupant.to_bare())
        {
            return self.open_private_chat(&occupant);
        }
        let jid = BareJid::new(address.trim())
            .ok()
            .filter(|jid| jid.node().is_some())
            .ok_or_else(|| anyhow!("enter an address like friend@example.org"))?;
        if jid == self.own {
            anyhow::bail!("that is your own address");
        }
        if self.rooms.contains_key(&jid) {
            anyhow::bail!("{jid} is a room you joined");
        }
        if !self.contacts.subscriptions.contains_key(&jid) {
            // Into the roster first, so the contact shows before they
            // answer. (A roster set replaces an item, name included, so
            // only for new ones.)
            let item = RosterItem {
                jid: jid.clone(),
                name: None,
                subscription: Subscription::None,
                ask: Ask::None,
                groups: vec![],
                approved: None,
            };
            let id = self.next_id("roster-add");
            let roster = Roster {
                ver: None,
                items: vec![item],
            };
            self.send(Iq::from_set(id, roster).into()).await?;
        }
        // Adding someone who asked to add the user accepts them too.
        if self.contacts.requests.remove(&jid) {
            self.send(Presence::subscribed().with_to(jid.clone()).into())
                .await?;
        }
        if self.contact_status(&jid) == ContactStatus::NotAdded {
            self.send(self.contact_request_to(&jid).into()).await?;
        }
        self.update_contact(&jid);
        self.ctx
            .events
            .send(RoomEvent::ConversationReady(ConversationId(
                jid.to_string(),
            )));
        Ok(())
    }

    pub(crate) async fn answer_contact_request(
        &mut self,
        jid: BareJid,
        accept: bool,
    ) -> Result<()> {
        self.contacts.requests.remove(&jid);
        if accept {
            self.send(Presence::subscribed().with_to(jid.clone()).into())
                .await?;
            // Add them back, as they presumably expect.
            if self.contact_status(&jid) == ContactStatus::NotAdded {
                self.send(self.contact_request_to(&jid).into()).await?;
            }
        } else {
            let decline = Presence::new(PresenceType::Unsubscribed).with_to(jid.clone());
            self.send(decline.into()).await?;
        }
        self.update_contact(&jid);
        Ok(())
    }
}
