// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! What changed in a room, or in who is in it, in a sentence each: the
//! state events of its timeline.

use caelum_core::{ChangeKind, ChangedMember, RoomChange};
use matrix_sdk::ruma::events::StateEventContentChange as Change;
use matrix_sdk::ruma::events::policy::rule::{PolicyRuleEventContent, Recommendation};
use matrix_sdk::ruma::events::room::history_visibility::HistoryVisibility;
use matrix_sdk::ruma::events::room::join_rules::JoinRule;
use matrix_sdk::ruma::events::room::power_levels::RoomPowerLevelsEventContent;
use matrix_sdk::ruma::{Int, OwnedUserId, UserId};
use matrix_sdk_ui::timeline::{
    AnyOtherStateEventContentChange as State, EventTimelineItem, MemberProfileChange,
    MembershipChange, RoomMembershipChange, TimelineItemContent,
};

use crate::convert::{Own, sender_name};
use crate::topic;

/// The longest topic told in full, in characters.
const LONGEST_TOPIC: usize = 200;

/// Someone in a sentence: the user is "You", or "you" where something is
/// done to them.
struct Who {
    id: String,
    name: String,
    own: bool,
}

impl Who {
    fn new(id: &UserId, name: Option<String>, own: &Own) -> Self {
        Self {
            name: name
                .filter(|name| !name.trim().is_empty())
                .unwrap_or_else(|| id.to_string()),
            id: id.to_string(),
            own: id == own.user,
        }
    }

    fn does(&self) -> &str {
        if self.own { "You" } else { &self.name }
    }

    fn done_to(&self) -> &str {
        if self.own { "you" } else { &self.name }
    }

    fn whose(&self) -> String {
        match self.own {
            true => "your".to_owned(),
            false => format!("{}’s", self.name),
        }
    }

    /// What they changed of their own.
    fn their(&self) -> &str {
        if self.own { "your" } else { "their" }
    }

    fn is_now(&self) -> &str {
        if self.own { "are" } else { "is" }
    }

    fn member(self) -> ChangedMember {
        ChangedMember {
            id: self.id,
            name: self.name,
            own: self.own,
        }
    }
}

/// What an event changed and the words for it, or `None` if it is a message,
/// or not worth a word.
pub(crate) fn change(event: &EventTimelineItem, own: &Own) -> Option<(RoomChange, String)> {
    let name = sender_name(event.sender(), event.sender_profile());
    let actor = Who::new(event.sender(), Some(name), own);
    match event.content() {
        TimelineItemContent::MembershipChange(change) => membership(change, &actor, own),
        TimelineItemContent::ProfileChange(change) => profile(change, &actor),
        TimelineItemContent::OtherState(state) => {
            let (what, did) = room(state.content())?;
            let change = RoomChange { what, member: None };
            Some((change, format!("{} {did}", actor.does())))
        }
        _ => None,
    }
}

fn membership(
    change: &RoomMembershipChange,
    actor: &Who,
    own: &Own,
) -> Option<(RoomChange, String)> {
    let reason = match change.content() {
        Change::Original { content, .. } => content.reason.clone(),
        Change::Redacted(_) => None,
    };
    let member = Who::new(change.user_id(), change.display_name(), own);
    let (what, words) = joined_or_left(change.change()?, actor, &member, reason)?;
    let member = Some(member.member());
    Some((RoomChange { what, member }, words))
}

fn joined_or_left(
    change: MembershipChange,
    actor: &Who,
    member: &Who,
    reason: Option<String>,
) -> Option<(ChangeKind, String)> {
    use MembershipChange as M;
    let (by, on) = (actor.does(), member.done_to());
    let (what, words) = match change {
        M::Joined | M::InvitationAccepted => {
            (ChangeKind::Joined, format!("{} joined", member.does()))
        }
        M::Left => (ChangeKind::Left, format!("{} left", member.does())),
        M::Invited => (ChangeKind::Invited, format!("{by} invited {on}")),
        M::KnockAccepted => (ChangeKind::Invited, format!("{by} let {on} in")),
        M::InvitationRejected => (
            ChangeKind::Declined,
            format!("{} declined the invitation", member.does()),
        ),
        M::InvitationRevoked => (
            ChangeKind::Uninvited,
            format!("{by} withdrew {} invitation", member.whose()),
        ),
        M::Kicked => (ChangeKind::Removed, format!("{by} removed {on}")),
        M::Banned | M::KickedAndBanned => (ChangeKind::Banned, format!("{by} banned {on}")),
        M::Unbanned => (ChangeKind::Unbanned, format!("{by} unbanned {on}")),
        M::Knocked => (
            ChangeKind::Asked,
            format!("{} asked to join", member.does()),
        ),
        M::KnockRetracted => (
            ChangeKind::NotLetIn,
            format!(
                "{} withdrew {} request to join",
                member.does(),
                member.their()
            ),
        ),
        M::KnockDenied => (
            ChangeKind::NotLetIn,
            format!("{by} declined {} request to join", member.whose()),
        ),
        M::None | M::Error | M::NotImplemented => return None,
    };
    let reason = reason.filter(|reason| !reason.trim().is_empty());
    Some((
        what,
        match reason {
            Some(reason) => format!("{words}: {}", reason.trim()),
            None => words,
        },
    ))
}

fn profile(change: &MemberProfileChange, actor: &Who) -> Option<(RoomChange, String)> {
    let named = change
        .displayname_change()
        .map(|name| (name.old.as_deref(), name.new.as_deref()));
    let pictured = change
        .avatar_url_change()
        .map(|picture| picture.new.is_some());
    let words = renamed_or_pictured(named, pictured, actor)?;
    let change = RoomChange {
        what: ChangeKind::Profile,
        member: Some(ChangedMember {
            id: actor.id.clone(),
            name: actor.name.clone(),
            own: actor.own,
        }),
    };
    Some((change, words))
}

/// `named` has the name before and the one now, `pictured` whether they have
/// a picture now, for what changed.
fn renamed_or_pictured(
    named: Option<(Option<&str>, Option<&str>)>,
    pictured: Option<bool>,
    actor: &Who,
) -> Option<String> {
    let their = actor.their();
    let picture = pictured.map(|there| match there {
        true => format!("changed {their} picture"),
        false => format!("removed {their} picture"),
    });
    let Some((old, new)) = named else {
        return Some(format!("{} {}", actor.does(), picture?));
    };
    // The profile of the event is the new one already.
    let before = match actor.own {
        true => "You",
        false => old.unwrap_or(&actor.id),
    };
    let name = match new {
        Some(new) => format!("{before} {} now called {new}", actor.is_now()),
        None => format!("{before} removed {their} name"),
    };
    Some(match picture {
        Some(picture) => format!("{name} and {picture}"),
        None => name,
    })
}

/// What someone did to the room, as a sentence without its subject.
fn room(state: &State) -> Option<(ChangeKind, String)> {
    let did = match state {
        State::RoomCreate(_) => return Some((ChangeKind::Created, "created this room".to_owned())),
        State::RoomName(Change::Original { content, .. }) => match content.name.trim() {
            "" => "removed the room’s name".to_owned(),
            name => format!("named the room “{name}”"),
        },
        State::RoomTopic(Change::Original { content, .. }) => {
            match topic::words(content).as_str() {
                "" => "removed the topic".to_owned(),
                topic => format!("changed the topic to “{}”", shortened(topic)),
            }
        }
        State::RoomAvatar(Change::Original { content, .. }) => match content.url {
            Some(_) => "changed the room’s picture".to_owned(),
            None => "removed the room’s picture".to_owned(),
        },
        State::RoomEncryption(Change::Original { .. }) => "turned on encryption".to_owned(),
        State::RoomTombstone(Change::Original { .. }) => {
            "replaced this room with a new one".to_owned()
        }
        State::RoomCanonicalAlias(Change::Original {
            content,
            prev_content,
        }) => {
            let before = prev_content
                .as_ref()
                .and_then(|before| before.alias.as_ref());
            match &content.alias {
                Some(alias) if before != Some(alias) => {
                    format!("changed the room’s address to {alias}")
                }
                None if before.is_some() => "removed the room’s address".to_owned(),
                _ => "changed the room’s other addresses".to_owned(),
            }
        }
        State::RoomPinnedEvents(Change::Original {
            content,
            prev_content,
        }) => {
            let before = prev_content
                .as_ref()
                .and_then(|before| before.pinned.as_ref());
            let had = before.map_or(0, Vec::len);
            match content.pinned.len() {
                now if now > had => "pinned a message",
                now if now < had => "unpinned a message",
                _ => "changed the pinned messages",
            }
            .to_owned()
        }
        // The rules a room starts with are no change.
        State::RoomJoinRules(Change::Original {
            content,
            prev_content: Some(_),
        }) => match content.join_rule {
            JoinRule::Public => "let anyone join",
            JoinRule::Invite => "let only people join who are invited",
            JoinRule::Knock => "let people ask to join",
            _ => "changed who can join",
        }
        .to_owned(),
        State::RoomHistoryVisibility(Change::Original {
            content,
            prev_content: Some(_),
        }) => match content.history_visibility {
            HistoryVisibility::WorldReadable => "let anyone read the messages",
            HistoryVisibility::Shared => "let members read all earlier messages",
            HistoryVisibility::Invited => "let members read messages from their invitation on",
            HistoryVisibility::Joined => "let members read messages from when they joined on",
            _ => "changed who can read earlier messages",
        }
        .to_owned(),
        State::RoomPowerLevels(Change::Original {
            content,
            prev_content: Some(before),
        }) => powers(content, &before.users, before.users_default),
        State::RoomServerAcl(Change::Original {
            prev_content: Some(_),
            ..
        }) => "changed which servers can take part".to_owned(),
        State::_Custom { event_type } if event_type == "m.room.policy" => {
            "changed which server checks what people send".to_owned()
        }
        State::PolicyRuleUser(Change::Original { content, .. }) => banned(&content.0),
        State::PolicyRuleServer(Change::Original { content, .. }) => banned(&content.0),
        State::PolicyRuleRoom(Change::Original { content, .. }) => banned(&content.0),
        _ => return None,
    };
    Some((ChangeKind::Room, did))
}

/// What a rule of a policy list does.
fn banned(rule: &PolicyRuleEventContent) -> String {
    let entity = &rule.entity;
    match (&rule.recommendation, rule.reason.trim()) {
        (Recommendation::Ban, "") => format!("put {entity} on the list"),
        (Recommendation::Ban, reason) => {
            format!("put {entity} on the list: {}", shortened(reason))
        }
        _ => format!("changed the rule about {entity}"),
    }
}

/// `text` cut to a length that a line of the timeline takes.
fn shortened(text: &str) -> String {
    match text.char_indices().nth(LONGEST_TOPIC) {
        Some((cut, _)) => format!("{}…", text[..cut].trim_end()),
        None => text.to_owned(),
    }
}

/// How the power levels changed: who got which role, if that is for one
/// person only.
fn powers(
    now: &RoomPowerLevelsEventContent,
    before: &std::collections::BTreeMap<OwnedUserId, Int>,
    default_before: Int,
) -> String {
    let changed: Vec<&OwnedUserId> = now
        .users
        .keys()
        .chain(before.keys())
        .filter(|user| {
            let now = now.users.get(*user).copied().unwrap_or(now.users_default);
            let before = before.get(*user).copied().unwrap_or(default_before);
            now != before
        })
        .collect();
    match changed.as_slice() {
        [] => "changed what members may do".to_owned(),
        [user, rest @ ..] if rest.iter().all(|other| other == user) => {
            let level = now.users.get(*user).copied().unwrap_or(now.users_default);
            let role = match i64::from(level) {
                100.. => "an admin",
                50..=99 => "a moderator",
                _ => "an ordinary member",
            };
            format!("made {user} {role}")
        }
        _ => "changed what several members may do".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn who(name: &str, own: bool) -> Who {
        Who {
            id: format!("@{}:example.org", name.to_lowercase()),
            name: name.into(),
            own,
        }
    }

    #[test]
    fn comings_and_goings_are_told_from_the_users_side() {
        let (ann, bo, me) = (who("Ann", false), who("Bo", false), who("Me", true));
        let told = |change, actor, member, reason: Option<&str>| {
            joined_or_left(change, actor, member, reason.map(Into::into)).map(|(_, words)| words)
        };
        use MembershipChange as M;
        for (change, actor, member, words) in [
            (M::Joined, &ann, &ann, "Ann joined"),
            (M::InvitationAccepted, &me, &me, "You joined"),
            (M::Invited, &ann, &bo, "Ann invited Bo"),
            (M::Invited, &ann, &me, "Ann invited you"),
            (M::Kicked, &me, &bo, "You removed Bo"),
            (
                M::InvitationRevoked,
                &ann,
                &bo,
                "Ann withdrew Bo’s invitation",
            ),
            (
                M::KnockDenied,
                &ann,
                &me,
                "Ann declined your request to join",
            ),
            (
                M::KnockRetracted,
                &bo,
                &bo,
                "Bo withdrew their request to join",
            ),
        ] {
            assert_eq!(told(change, actor, member, None).as_deref(), Some(words));
        }
        assert_eq!(
            told(M::KickedAndBanned, &ann, &bo, Some(" spam ")).as_deref(),
            Some("Ann banned Bo: spam")
        );
        assert_eq!(
            told(M::Left, &ann, &ann, Some("")).as_deref(),
            Some("Ann left")
        );
        assert_eq!(told(M::None, &ann, &ann, None), None);
    }

    #[test]
    fn new_names_are_told_with_the_old_one() {
        let (anna, me) = (who("Anna", false), who("Me", true));
        let told = |named, pictured, actor| renamed_or_pictured(named, pictured, actor).unwrap();
        assert_eq!(
            told(Some((Some("Ann"), Some("Anna"))), None, &anna),
            "Ann is now called Anna"
        );
        assert_eq!(
            told(Some((None, Some("Anna"))), Some(true), &anna),
            "@anna:example.org is now called Anna and changed their picture"
        );
        assert_eq!(
            told(Some((Some("Ann"), None)), None, &anna),
            "Ann removed their name"
        );
        assert_eq!(
            told(Some((Some("I"), Some("Me"))), None, &me),
            "You are now called Me"
        );
        assert_eq!(told(None, Some(false), &me), "You removed your picture");
        // As after the event was deleted.
        assert_eq!(renamed_or_pictured(None, None, &anna), None);
    }

    #[test]
    fn one_persons_new_role_is_named() {
        let levels = |users: &[(&str, i64)]| -> RoomPowerLevelsEventContent {
            let users: serde_json::Map<_, _> = users
                .iter()
                .map(|(user, level)| (format!("@{user}:example.org"), (*level).into()))
                .collect();
            serde_json::from_value(serde_json::json!({ "users": users })).unwrap()
        };
        let told = |before: &[(&str, i64)], now: &[(&str, i64)]| {
            let before = levels(before);
            powers(&levels(now), &before.users, before.users_default)
        };
        assert_eq!(
            told(&[("ann", 100)], &[("ann", 100), ("bo", 50)]),
            "made @bo:example.org a moderator"
        );
        assert_eq!(
            told(&[("ann", 100), ("bo", 50)], &[("ann", 100)]),
            "made @bo:example.org an ordinary member"
        );
        assert_eq!(
            told(&[("ann", 50), ("bo", 50)], &[("ann", 100), ("bo", 0)]),
            "changed what several members may do"
        );
        assert_eq!(
            told(&[("ann", 100)], &[("ann", 100)]),
            "changed what members may do"
        );
    }

    #[test]
    fn long_topics_are_cut() {
        assert_eq!(shortened("short"), "short");
        let long = shortened(&"ä".repeat(LONGEST_TOPIC + 1));
        assert_eq!(long.chars().count(), LONGEST_TOPIC + 1);
        assert!(long.ends_with('…'));
    }
}
