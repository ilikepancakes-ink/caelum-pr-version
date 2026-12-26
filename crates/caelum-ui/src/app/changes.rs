// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! What changed in a room, among its messages: a line for each change, and
//! one line for a run of them until the user opens it.

use std::collections::HashSet;

use caelum_core::{ChangeKind, ChangedMember, Message, MessageKind};
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _,
};

use super::{CaelumApp, day, format_time, message_order};
use crate::icons::{Icon, icon};
use crate::theme::{Palette, Type as _};
use crate::widgets::selectable_in_order;
use crate::zoom::px;

/// How many people a line names before it counts the rest.
const NAMED: usize = 3;
/// What the id of the line for a run starts with, before that of the run's
/// first change.
const RUN: &str = "changes-";

/// `messages` with each run of changes folded into a line that sums them up,
/// or, for those with a change in `open`, under such a line.
pub(super) fn fold(messages: Vec<Message>, open: &HashSet<String>) -> Vec<Message> {
    let mut folded = Vec::with_capacity(messages.len());
    let mut messages = messages.into_iter().peekable();
    while let Some(message) = messages.next() {
        if message.kind != MessageKind::Change {
            folded.push(message);
            continue;
        }
        let of_day = day(message.timestamp_ms);
        let mut run = vec![message];
        while let Some(next) =
            messages.next_if(|m| m.kind == MessageKind::Change && day(m.timestamp_ms) == of_day)
        {
            run.push(next);
        }
        if run.len() == 1 {
            folded.append(&mut run);
            continue;
        }
        let first = &run[0];
        folded.push(Message {
            kind: MessageKind::Change,
            // For when it is over, as after the last message before it.
            ..Message::text(
                format!("{RUN}{}", first.id),
                first.sender_id.clone(),
                summary(&run),
                first.timestamp_ms,
            )
        });
        if run.iter().any(|m| open.contains(&m.id)) {
            folded.append(&mut run);
        }
    }
    folded
}

/// Whether `message` is the line for a run.
fn is_run(message: &Message) -> bool {
    message.kind == MessageKind::Change && message.id.starts_with(RUN)
}

/// What a run of changes comes to, in a line.
fn summary(run: &[Message]) -> String {
    let mut parts: Vec<String> = Vec::new();
    let changes = || run.iter().filter_map(|m| Some((m, m.change.as_ref()?)));
    let created = changes().find(|(_, change)| change.what == ChangeKind::Created);
    parts.extend(created.map(|(message, _)| message.body.clone()));
    // What there is to say of each person, in the order they first came up:
    // the last of it, and whether they came and went.
    let mut people: Vec<(&ChangedMember, Outcome)> = Vec::new();
    for (message, change) in changes() {
        let Some(member) = &change.member else {
            continue;
        };
        // Whoever makes a room joins it.
        let creator = created.is_some_and(|(created, _)| created.sender_id == message.sender_id);
        if creator && change.what == ChangeKind::Joined {
            continue;
        }
        match people.iter_mut().find(|(known, _)| known.id == member.id) {
            Some((known, outcome)) => {
                *known = member;
                *outcome = outcome.then(change.what);
            }
            None => people.push((member, Outcome::Once(change.what))),
        }
    }
    let mut told: Vec<Outcome> = Vec::new();
    for (_, outcome) in &people {
        if told.contains(outcome) {
            continue;
        }
        told.push(*outcome);
        let who: Vec<&ChangedMember> = people
            .iter()
            .filter(|(_, other)| other == outcome)
            .map(|(member, _)| *member)
            .collect();
        parts.push(format!("{} {}", names(&who), outcome.words(&who)));
    }
    let room: Vec<&Message> = changes()
        .filter(|(_, change)| change.what == ChangeKind::Room)
        .map(|(message, _)| message)
        .collect();
    match room.as_slice() {
        [] => {}
        [one] => parts.push(one.body.clone()),
        several => parts.push(format!("{} changes to the room", several.len())),
    }
    parts.join(" · ")
}

/// What became of a person in a run of changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome {
    Once(ChangeKind),
    /// Joined and left again.
    CameAndWent,
    /// Left and joined again.
    WentAndCame,
}

impl Outcome {
    /// With `next` after it.
    fn then(self, next: ChangeKind) -> Self {
        match (self, next) {
            (Self::Once(ChangeKind::Joined) | Self::CameAndWent, ChangeKind::Left) => {
                Self::CameAndWent
            }
            (Self::Once(ChangeKind::Left) | Self::WentAndCame, ChangeKind::Joined) => {
                Self::WentAndCame
            }
            (Self::CameAndWent, ChangeKind::Joined) => Self::Once(ChangeKind::Joined),
            (Self::WentAndCame, ChangeKind::Left) => Self::Once(ChangeKind::Left),
            // Another name says less than whether they are there.
            (before, ChangeKind::Profile) => before,
            (_, next) => Self::Once(next),
        }
    }

    /// What `who` did, or was done to them.
    fn words(self, who: &[&ChangedMember]) -> String {
        let were = match who {
            [one] if !one.own => "was",
            _ => "were",
        };
        let their = match who {
            [one] if one.own => "your",
            _ => "their",
        };
        match self {
            Self::CameAndWent => "joined and left".to_owned(),
            Self::WentAndCame => "left and came back".to_owned(),
            Self::Once(what) => match what {
                ChangeKind::Joined => "joined".to_owned(),
                ChangeKind::Left => "left".to_owned(),
                ChangeKind::Invited => format!("{were} invited"),
                ChangeKind::Declined => format!("declined {their} invitation"),
                ChangeKind::Uninvited => format!("{were} invited no longer"),
                ChangeKind::Removed => format!("{were} removed"),
                ChangeKind::Banned => format!("{were} banned"),
                ChangeKind::Unbanned => format!("{were} unbanned"),
                ChangeKind::Asked => "asked to join".to_owned(),
                ChangeKind::NotLetIn => format!("{were} not let in"),
                ChangeKind::Profile => format!("changed {their} name or picture"),
                // About nobody.
                ChangeKind::Created | ChangeKind::Room => String::new(),
            },
        }
    }
}

/// "You, Ann and 3 others".
fn names(who: &[&ChangedMember]) -> String {
    let own = who.iter().any(|member| member.own);
    let mut names: Vec<&str> = own.then_some("You").into_iter().collect();
    names.extend(who.iter().filter(|m| !m.own).map(|m| m.name.as_str()));
    let named = match names.len() {
        n if n <= NAMED => n,
        _ => NAMED - 1,
    };
    let rest = match names.len() - named {
        0 => names[named - 1].to_owned(),
        others => format!("{others} others"),
    };
    let before = &names[..if named == names.len() {
        named - 1
    } else {
        named
    }];
    match before {
        [] => rest,
        _ => format!("{} and {rest}", before.join(", ")),
    }
}

fn sign(message: &Message) -> Icon {
    let what = message.change.as_ref().map(|change| change.what);
    match what {
        Some(ChangeKind::Joined | ChangeKind::Asked) => Icon::DoorOpen,
        Some(ChangeKind::Invited | ChangeKind::Unbanned) => Icon::UserPlus,
        Some(ChangeKind::Left) => Icon::LogOut,
        Some(
            ChangeKind::Removed
            | ChangeKind::Banned
            | ChangeKind::Declined
            | ChangeKind::Uninvited
            | ChangeKind::NotLetIn,
        ) => Icon::UserMinus,
        Some(ChangeKind::Profile) => Icon::UserRound,
        Some(ChangeKind::Created | ChangeKind::Room) | None => Icon::Pencil,
    }
}

impl CaelumApp {
    /// Opens or folds the run of changes under the line `id`.
    fn toggle_changes(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(first) = id.strip_prefix(RUN) else {
            return;
        };
        let changes: Vec<String> = {
            let chat = self.chat.read(cx);
            let messages = chat.active_timeline().map_or(&[][..], |t| t.messages());
            let of_day = messages
                .iter()
                .find(|m| m.id == first)
                .and_then(|m| day(m.timestamp_ms));
            messages
                .iter()
                .skip_while(|m| m.id != first)
                .take_while(|m| m.kind == MessageKind::Change && day(m.timestamp_ms) == of_day)
                .map(|m| m.id.clone())
                .collect()
        };
        self.messages.toggle_changes(changes);
        self.sync_timeline(cx);
    }

    /// Shows a change that is folded into a run, if the message with this
    /// event ID is one.
    pub(super) fn unfold_change(&mut self, event_id: &str, cx: &mut Context<Self>) {
        let change = self.chat.read(cx).active_timeline().and_then(|t| {
            let found = t.messages().iter().find(|m| {
                m.kind == MessageKind::Change && m.event_id.as_deref() == Some(event_id)
            })?;
            Some(found.id.clone())
        });
        if let Some(id) = change
            && self.messages.find(&id).is_none()
        {
            self.messages.toggle_changes(vec![id]);
            self.sync_timeline(cx);
        }
    }

    /// The line for a change, or for a run of them.
    pub(super) fn render_change(
        &self,
        ix: usize,
        message: &Message,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let muted = palette.muted_foreground;
        let (gutter, gap) = self.message_columns();
        let run = is_run(message);
        let next = self.messages.shown.get(ix + 1);
        // Its changes show under it.
        let open = run && next.is_some_and(|m| message.id.strip_prefix(RUN) == Some(m.id.as_str()));
        let glyph = match (run, open) {
            (true, true) => Icon::ChevronDown,
            (true, false) => Icon::ChevronRight,
            (false, _) => sign(message),
        };
        let jumped = self.open.jumped.as_ref() == Some(&message.id);
        let hover = palette.fill_hover;
        let id = gpui::ElementId::Name(format!("change-{}", message.id).into());
        let text = match run {
            // It takes the press.
            true => div().child(message.body.clone()).into_any_element(),
            false => selectable_in_order(
                gpui::ElementId::Name(format!("change-text-{}", message.id).into()),
                message.body.clone(),
                message_order(ix),
            )
            .into_any_element(),
        };
        let key = message.id.clone();
        div()
            .id(id)
            .debug_selector(|| format!("change-{}", message.id))
            .flex()
            .items_start()
            .gap(px(gap))
            .px_4()
            .py(px(2.))
            .t_small()
            .text_color(muted)
            .when(jumped, |d| d.bg(palette.fill_selected))
            .child(
                div()
                    .flex_none()
                    .w(px(gutter))
                    .h(px(20.))
                    .flex()
                    .items_center()
                    .justify_end()
                    .child(icon(glyph, 14., palette.faint)),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .child(div().min_w_0().child(text))
                    .child(
                        div()
                            .flex_none()
                            .t_meta()
                            // On the text's baseline.
                            .line_height(px(20.))
                            .text_color(palette.faint)
                            .child(format_time(message.timestamp_ms)),
                    ),
            )
            .when(run, |d| {
                d.cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_changes(&key, cx)))
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use caelum_core::RoomChange;

    const NOON: i64 = 12 * 60 * 60 * 1000;
    const DAY: i64 = 24 * 60 * 60 * 1000;

    fn change(id: usize, name: &str, what: ChangeKind, at: i64) -> Message {
        let member =
            (!matches!(what, ChangeKind::Room | ChangeKind::Created)).then(|| ChangedMember {
                id: format!("@{name}"),
                name: name.into(),
                own: name == "Me",
            });
        Message {
            kind: MessageKind::Change,
            change: Some(RoomChange { what, member }),
            ..Message::text(
                format!("{id}"),
                format!("@{name}"),
                format!("{name} did"),
                at,
            )
        }
    }

    fn told(changes: &[(&str, ChangeKind)]) -> String {
        let run: Vec<Message> = changes
            .iter()
            .enumerate()
            .map(|(i, (name, what))| change(i, name, *what, NOON))
            .collect();
        summary(&run)
    }

    #[test]
    fn a_run_of_changes_folds_into_a_line() {
        use ChangeKind::*;
        let hi = Message::text("hi", "@Ann", "hi", NOON);
        let messages = vec![
            change(1, "Ann", Joined, NOON),
            hi.clone(),
            change(2, "Bo", Joined, NOON),
            change(3, "Cy", Left, NOON + 1),
            change(4, "Di", Joined, NOON + DAY),
            change(5, "Ed", Joined, NOON + DAY),
        ];
        let ids = |open: &[&str]| -> Vec<String> {
            let open = open.iter().map(|id| id.to_string()).collect();
            let shown = fold(messages.clone(), &open);
            shown.into_iter().map(|m| m.id).collect()
        };
        assert_eq!(ids(&[]), ["1", "hi", "changes-2", "changes-4"]);
        assert_eq!(ids(&["3"]), ["1", "hi", "changes-2", "2", "3", "changes-4"]);
        let line = fold(messages.clone(), &HashSet::new()).swap_remove(2);
        assert_eq!(line.body, "Bo joined · Cy left");
        assert_eq!(line.kind, MessageKind::Change);
    }

    #[test]
    fn a_run_says_what_became_of_each_person() {
        use ChangeKind::*;
        assert_eq!(
            told(&[("Ann", Joined), ("Bo", Joined), ("Me", Joined)]),
            "You, Ann and Bo joined"
        );
        assert_eq!(
            told(&[
                ("A", Left),
                ("B", Left),
                ("C", Left),
                ("D", Left),
                ("E", Left)
            ]),
            "A, B and 3 others left"
        );
        assert_eq!(
            told(&[("Ann", Joined), ("Ann", Profile), ("Ann", Left)]),
            "Ann joined and left"
        );
        assert_eq!(
            told(&[("Ann", Left), ("Ann", Joined)]),
            "Ann left and came back"
        );
        assert_eq!(told(&[("Bo", Invited), ("Bo", Joined)]), "Bo joined");
        assert_eq!(
            told(&[("Me", Banned), ("Bo", Banned)]),
            "You and Bo were banned"
        );
        assert_eq!(
            told(&[("Bo", Invited), ("Cy", Removed)]),
            "Bo was invited · Cy was removed"
        );
        assert_eq!(told(&[("Me", Profile)]), "You changed your name or picture");
    }

    #[test]
    fn a_new_room_starts_with_who_made_it() {
        use ChangeKind::*;
        assert_eq!(
            told(&[
                ("Ann", Created),
                ("Ann", Joined),
                ("Ann", Room),
                ("Bo", Invited)
            ]),
            "Ann did · Bo was invited · Ann did"
        );
        assert_eq!(
            told(&[
                ("Ann", Created),
                ("Ann", Joined),
                ("Ann", Room),
                ("Ann", Room)
            ]),
            "Ann did · 2 changes to the room"
        );
    }
}
