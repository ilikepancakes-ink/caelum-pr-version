// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The room list, and coming into rooms and leaving them.

use std::time::Duration;

use caelum_core::{
    AccountCommand, AccountEvent, BackendCommand, BackendEvent, ConversationCommand,
    ConversationId, InviteFilter, InviteRules, MediaPreviews, Message, MessageCommand, MessageKind,
    MessageState, RoomCommand, RoomEvent, ShowPictures, ThreadCommand, TimelineEvent,
};
use matrix_sdk::room::MessagesOptions;
use matrix_sdk::ruma::api::client::room::create_room;
use matrix_sdk::ruma::events::relation::Thread;
use matrix_sdk::ruma::events::room::history_visibility::{
    HistoryVisibility, RoomHistoryVisibilityEventContent,
};
use matrix_sdk::ruma::events::room::message::{MessageType, Relation, RoomMessageEventContent};
use matrix_sdk::ruma::events::{InitialStateEvent, Mentions};

use crate::common::STEP;
use crate::support::{
    Anemo, OtherDevice, expect_details, expect_listed, expect_notification, expect_thread,
    expect_timeline, homeserver, hs_name, register, room_settings, unique,
};

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn an_account_without_rooms_finishes_syncing() {
    let hs = homeserver();
    let user = unique("empty");
    register(&hs, &user).await;
    let anemo = Anemo::sign_in(&hs, &user);
    anemo
        .expect("syncing", |e| match e {
            BackendEvent::Status(s) if s == "Syncing…" => Some(()),
            _ => None,
        })
        .await;
    anemo
        .expect("the end of syncing", |e| match e {
            BackendEvent::Status(s) if s.is_empty() => Some(()),
            BackendEvent::Room(RoomEvent::ConversationsReset(list)) => {
                assert!(list.is_empty(), "a new account has no rooms");
                None
            }
            _ => None,
        })
        .await;
    anemo.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "creates 201 rooms on CAELUM_TEST_HOMESERVER"]
async fn room_list_includes_rooms_beyond_the_first_two_hundred() {
    let hs = homeserver();
    let user = unique("rooms");
    register(&hs, &user).await;
    let other = OtherDevice::sign_in(&hs, &user).await;
    for _ in 0..201 {
        other.client.create_room(Default::default()).await.unwrap();
    }
    let anemo = Anemo::sign_in(&hs, &user);
    anemo
        .expect("all 201 rooms", |event| match event {
            BackendEvent::Room(RoomEvent::ConversationsReset(list)) if list.len() == 201 => {
                Some(())
            }
            _ => None,
        })
        .await;
    anemo.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a homeserver; see the module docs"]
async fn a_public_room_is_read_without_joining_it() {
    let hs = homeserver();
    let (user, friend) = (unique("user"), unique("friend"));
    for name in [&user, &friend] {
        register(&hs, name).await;
    }
    let friend = OtherDevice::sign_in(&hs, &friend).await.client;
    let account = friend.account();
    account.set_display_name(Some("Frida")).await.unwrap();
    let mut request = create_room::v3::Request::new();
    request.preset = Some(create_room::v3::RoomPreset::PublicChat);
    request.name = Some("Open house".into());
    request.topic = Some("Come and look".into());
    let closed = ConversationId({
        let room = friend.create_room(request.clone()).await.unwrap();
        room.room_id().to_string()
    });
    let visibility = RoomHistoryVisibilityEventContent::new(HistoryVisibility::WorldReadable);
    request.initial_state = vec![InitialStateEvent::with_empty_state_key(visibility).to_raw_any()];
    let room = friend.create_room(request).await.unwrap();
    let id = ConversationId(room.room_id().to_string());
    let say = async |body: String| {
        let content = RoomMessageEventContent::text_plain(body);
        room.send(content).await.unwrap().response.event_id
    };
    let mut root = None;
    for n in 0..60 {
        root = Some(say(format!("message {n}")).await);
    }
    let root = root.unwrap();
    // The newest event is a reply in a thread, which is not one of the room's
    // own messages.
    let mut reply = RoomMessageEventContent::text_plain("in the thread");
    reply.relates_to = Some(Relation::Thread(Thread::plain(root.clone(), root.clone())));
    room.send(reply).await.unwrap();

    let anemo = Anemo::sign_in(&hs, &user);
    let preview = async |room: &ConversationId| {
        anemo.handle.send(RoomCommand::PreviewRoom {
            target: room.0.clone(),
            via: Vec::new(),
        });
        anemo
            .expect("what the server says about it", |e| match e {
                BackendEvent::Room(RoomEvent::RoomPreview { target, result })
                    if *target == room.0 =>
                {
                    Some(result.clone())
                }
                _ => None,
            })
            .await
            .unwrap()
    };

    // Only its members may read it.
    let closed = preview(&closed).await;
    assert!(!closed.world_readable);
    anemo.handle.send(RoomCommand::Visit(Box::new(closed)));
    let error = anemo
        .expect("why it cannot be read", |e| match e {
            BackendEvent::Error(error) => Some(error.clone()),
            _ => None,
        })
        .await;
    assert!(error.contains("cannot show this room"), "{error}");

    let open = preview(&id).await;
    assert!(open.world_readable && !open.room.joined);
    anemo.handle.send(RoomCommand::Visit(Box::new(open)));
    anemo
        .expect("the room", |e| match e {
            BackendEvent::Room(RoomEvent::ConversationUpserted(c)) if c.id == id => {
                (c.visit.is_some() && c.name == "Open house").then_some(())
            }
            _ => None,
        })
        .await;
    assert_eq!(anemo.ready("its messages").await, id);
    for command in [
        ConversationCommand::OpenConversation(id.clone()),
        ConversationCommand::MarkRead(id.clone()),
    ] {
        anemo.handle.send(command);
    }
    let bodies = |messages: &[Message]| -> Vec<String> {
        let texts = messages.iter().filter(|m| m.kind != MessageKind::Change);
        texts.map(|m| m.body.clone()).collect()
    };
    let shown = expect_timeline(&anemo, "names", &id, |messages| {
        let texts = || messages.iter().filter(|m| m.kind == MessageKind::Text);
        let named = texts().count() > 0 && texts().all(|m| m.sender_name == "Frida");
        named.then(|| messages.to_vec())
    })
    .await;
    let newest = shown.iter().rfind(|m| m.kind == MessageKind::Text).unwrap();
    assert_eq!(newest.body, "message 59");
    assert_eq!(newest.thread.as_ref().map(|t| t.replies), Some(1));

    // Back to the first one.
    let mut all = shown;
    for _ in 0..20 {
        if bodies(&all).contains(&"message 0".into()) {
            break;
        }
        let known = all.len();
        anemo
            .handle
            .send(ConversationCommand::LoadOlder(id.clone()));
        all = expect_timeline(&anemo, "older messages", &id, |messages| {
            (messages.len() > known).then(|| messages.to_vec())
        })
        .await;
    }
    let wanted: Vec<_> = (0..60).map(|n| format!("message {n}")).collect();
    assert_eq!(bodies(&all), wanted);

    // What is sent meanwhile, more than once.
    for body in ["just now", "and now"] {
        say(body.into()).await;
        expect_timeline(&anemo, body, &id, |messages| {
            (bodies(messages).last()? == body).then_some(())
        })
        .await;
    }

    anemo.handle.send(ThreadCommand::OpenThread {
        conversation: id.clone(),
        root: root.to_string(),
    });
    anemo
        .handle
        .send(ThreadCommand::LoadOlderInThread(id.clone()));
    expect_thread(&anemo, "the thread, with names", &id, |messages| {
        let reply = messages.iter().find(|m| m.body == "in the thread")?;
        (reply.sender_name == "Frida").then_some(())
    })
    .await;
    // Nobody is told.
    let members = room
        .members(matrix_sdk::RoomMemberships::all())
        .await
        .unwrap();
    assert_eq!(members.len(), 1);

    // Once the user is in, it goes on as any other.
    anemo.handle.send(RoomCommand::Join {
        target: id.0.clone(),
        via: Vec::new(),
        reason: None,
    });
    assert_eq!(anemo.ready("joined").await, id);
    let joined = |c: &caelum_core::Conversation| c.joined();
    expect_listed(&anemo, "one of the user's", &id, Some(&joined)).await;
    anemo.handle.send(MessageCommand::SendText {
        conversation: id.clone(),
        body: "Hello from inside".into(),
        reply_to: None,
        mentions: Vec::new(),
        thread: None,
        preview: None,
    });
    expect_timeline(&anemo, "the user's own message", &id, |messages| {
        let own = messages.iter().find(|m| m.body == "Hello from inside")?;
        (own.own && matches!(own.state, MessageState::Sent | MessageState::Read)).then_some(())
    })
    .await;
    let start = std::time::Instant::now();
    say("Welcome".into()).await;
    expect_timeline(&anemo, "an answer", &id, |messages| {
        (bodies(messages).last()? == "Welcome").then_some(())
    })
    .await;
    assert!(
        start.elapsed() < Duration::from_secs(8),
        "it comes by sync, not by asking now and then"
    );
}

/// Waits until the room list shows `id` with the time of its latest event
/// and a line about it naming `who` and ending with `ending`. People go by
/// display name, or by user ID on servers that set none.
async fn expect_preview(anemo: &Anemo, id: &ConversationId, who: &str, ending: &str) {
    anemo
        .expect(
            &format!("a preview naming {who}, ending {ending:?}"),
            |e| match e {
                BackendEvent::Room(RoomEvent::ConversationsReset(list)) => list
                    .iter()
                    .find(|c| &c.id == id)
                    .filter(|c| c.last_activity_ms.is_some())
                    .and_then(|c| c.last_message.as_deref())
                    .filter(|m| m.contains(who) && m.ends_with(ending))
                    .map(|_| ()),
                _ => None,
            },
        )
        .await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn the_room_list_shows_each_rooms_latest_message() {
    let hs = homeserver();
    let me = unique("me");
    let friend = unique("friend");
    register(&hs, &me).await;
    register(&hs, &friend).await;
    let other = OtherDevice::sign_in(&hs, &friend).await;
    let my_id = format!("@{me}:{}", other.client.user_id().unwrap().server_name());
    let mut create = create_room::v3::Request::new();
    create.invite = vec![my_id.as_str().try_into().unwrap()];
    let room = other.client.create_room(create).await.unwrap();
    let id = ConversationId(room.room_id().to_string());

    let anemo = Anemo::sign_in(&hs, &me);
    anemo.handle.send(RoomCommand::Join {
        target: id.0.clone(),
        via: Vec::new(),
        reason: None,
    });
    expect_preview(&anemo, &id, &me, " joined").await;

    // A group room names who wrote it.
    room.send(RoomMessageEventContent::text_plain("hello there"))
        .await
        .unwrap();
    expect_preview(&anemo, &id, &friend, ": hello there").await;

    anemo
        .handle
        .send(ConversationCommand::OpenConversation(id.clone()));
    anemo.handle.send(MessageCommand::SendText {
        conversation: id.clone(),
        body: "hi back".into(),
        reply_to: None,
        mentions: Vec::new(),
        thread: None,
        preview: None,
    });
    let mine = expect_timeline(&anemo, "the message, sent", &id, |messages| {
        let m = messages.iter().find(|m| m.body == "hi back")?;
        (m.state == MessageState::Sent).then(|| m.id.clone())
    })
    .await;
    expect_preview(&anemo, &id, &me, ": hi back").await;

    anemo.handle.send(MessageCommand::EditMessage {
        conversation: id.clone(),
        message_id: mine,
        body: "hi back, edited".into(),
    });
    expect_preview(&anemo, &id, &me, ": hi back, edited").await;
    anemo.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn rooms_shared_with_someone_are_listed() {
    let hs = homeserver();
    let me = unique("me");
    let friend = unique("friend");
    register(&hs, &me).await;
    register(&hs, &friend).await;
    let other = OtherDevice::sign_in(&hs, &friend).await;
    let server = other.client.user_id().unwrap().server_name().to_owned();
    let my_id = format!("@{me}:{server}");
    let friend_id = format!("@{friend}:{server}");
    let anemo = Anemo::sign_in(&hs, &me);

    // Nothing shared yet.
    anemo
        .handle
        .send(AccountCommand::ListMutualRooms(friend_id.clone()));
    let rooms = anemo
        .expect("no rooms in common", |e| match e {
            BackendEvent::Account(AccountEvent::MutualRooms { user, rooms })
                if *user == friend_id =>
            {
                Some(rooms.clone())
            }
            _ => None,
        })
        .await;
    assert_eq!(rooms, Some(Vec::new()));

    let mut create = create_room::v3::Request::new();
    create.name = Some("Garden".into());
    create.invite = vec![my_id.as_str().try_into().unwrap()];
    let room = other.client.create_room(create).await.unwrap();
    let room_id = ConversationId(room.room_id().to_string());
    anemo.handle.send(RoomCommand::Join {
        target: room_id.0.clone(),
        via: Vec::new(),
        reason: None,
    });
    assert_eq!(anemo.ready("joined the garden").await, room_id);

    anemo
        .handle
        .send(AccountCommand::ListMutualRooms(friend_id.clone()));
    let rooms = anemo
        .expect("the garden in common", |e| match e {
            BackendEvent::Account(AccountEvent::MutualRooms { user, rooms })
                if *user == friend_id =>
            {
                Some(rooms.clone())
            }
            _ => None,
        })
        .await;
    assert_eq!(rooms, Some(vec![room_id]));
    anemo.stop().await;
}

/// The invitation says that the room is not encrypted, which has changed
/// since. What the user writes there right after joining is encrypted.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn the_first_message_in_a_joined_room_is_encrypted() {
    let hs = homeserver();
    let (me, friend) = (unique("me"), unique("friend"));
    register(&hs, &me).await;
    register(&hs, &friend).await;
    let other = OtherDevice::sign_in(&hs, &friend).await;
    let my_id = format!("@{me}:{}", other.client.user_id().unwrap().server_name());
    let anemo = Anemo::sign_in(&hs, &me);
    // By the invitation, and by its ID.
    for accept in [true, false] {
        let mut create = create_room::v3::Request::new();
        create.invite = vec![my_id.as_str().try_into().unwrap()];
        let room = other.client.create_room(create).await.unwrap();
        let id = ConversationId(room.room_id().to_string());
        expect_listed(&anemo, "invited", &id, Some(&|c| c.invite.is_some())).await;
        room.enable_encryption().await.unwrap();
        match accept {
            true => anemo.handle.send(ConversationCommand::AnswerInvite {
                conversation: id.clone(),
                accept,
            }),
            false => anemo.handle.send(RoomCommand::Join {
                target: id.0.clone(),
                via: Vec::new(),
                reason: None,
            }),
        }
        anemo.handle.send(MessageCommand::SendText {
            conversation: id.clone(),
            body: "just us?".into(),
            reply_to: None,
            mentions: Vec::new(),
            thread: None,
            preview: None,
        });
        let arrived = tokio::time::timeout(STEP, async {
            loop {
                let options = MessagesOptions::backward();
                let chunk = room.messages(options).await.unwrap().chunk;
                // What the friend cannot decrypt yet is encrypted too.
                let sealed = chunk.iter().find_map(|event| {
                    let kind = event.raw().get_field::<String>("type").ok()??;
                    match kind.as_str() {
                        "m.room.message" => Some(event.encryption_info().is_some()),
                        "m.room.encrypted" => Some(true),
                        _ => None,
                    }
                });
                if let Some(sealed) = sealed {
                    break sealed;
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        });
        assert!(arrived.await.expect("it arrived"), "it went in the clear");
    }
    anemo.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn invitations_and_direct_chats() {
    let hs = homeserver();
    let alice = unique("alice");
    let bob = unique("bob");
    let carol = unique("carol");
    for user in [&alice, &bob, &carol] {
        register(&hs, user).await;
    }
    let carol_client = OtherDevice::sign_in(&hs, &carol).await.client;
    let server = carol_client.user_id().unwrap().server_name().to_owned();
    let bob_id = format!("@{bob}:{server}");
    let alice_anemo = Anemo::sign_in(&hs, &alice);
    let bob_anemo = Anemo::sign_in(&hs, &bob);

    // A user ID that is not one is refused before anything is sent.
    alice_anemo
        .handle
        .send(AccountCommand::AddContact("bob".into()));
    alice_anemo
        .expect("the refusal", |e| match e {
            BackendEvent::Room(RoomEvent::NotReady(why)) => Some(why.clone()),
            _ => None,
        })
        .await;

    // Alice starts a direct chat; it is ready once created.
    alice_anemo
        .handle
        .send(AccountCommand::AddContact(format!(" {bob_id} ")));
    let room = alice_anemo
        .expect("the new chat", |e| match e {
            BackendEvent::Room(RoomEvent::ConversationReady(id)) => Some(id.clone()),
            _ => None,
        })
        .await;
    expect_listed(&alice_anemo, "the chat listed", &room, Some(&|_| true)).await;

    // Bob sees an invitation from Alice to a direct chat, with nothing to
    // show until he answers.
    expect_listed(
        &bob_anemo,
        "the invitation",
        &room,
        Some(&|c| {
            c.kind == caelum_core::ConversationKind::Direct
                && c.invite.as_ref().is_some_and(|i| {
                    i.inviter.as_deref().is_some_and(|n| n.contains(&alice))
                        && i.inviter_address
                            .as_deref()
                            .is_some_and(|a| a.starts_with(&format!("@{alice}:")))
                })
        }),
    )
    .await;
    bob_anemo
        .handle
        .send(ConversationCommand::OpenConversation(room.clone()));
    bob_anemo
        .expect("an empty timeline", |e| match e {
            BackendEvent::Timeline(TimelineEvent::HistoryExhausted(c)) if *c == room => Some(()),
            BackendEvent::Timeline(TimelineEvent::TimelineReset {
                conversation,
                messages,
            }) if *conversation == room => {
                assert!(messages.is_empty());
                None
            }
            _ => None,
        })
        .await;
    bob_anemo
        .handle
        .send(ConversationCommand::MarkRead(room.clone()));

    // He accepts: the chat is ready and no longer an invitation.
    bob_anemo.handle.send(ConversationCommand::AnswerInvite {
        conversation: room.clone(),
        accept: true,
    });
    bob_anemo
        .expect("joined", |e| match e {
            BackendEvent::Room(RoomEvent::ConversationReady(id)) if *id == room => Some(()),
            _ => None,
        })
        .await;
    expect_listed(
        &bob_anemo,
        "the joined chat",
        &room,
        Some(&|c| c.invite.is_none()),
    )
    .await;

    // Messages go both ways in the room he joined from the open invitation.
    alice_anemo
        .handle
        .send(ConversationCommand::OpenConversation(room.clone()));
    alice_anemo.handle.send(MessageCommand::SendText {
        conversation: room.clone(),
        body: "hello bob".into(),
        reply_to: None,
        mentions: Vec::new(),
        thread: None,
        preview: None,
    });
    expect_timeline(&bob_anemo, "Alice's message", &room, |messages| {
        messages.iter().any(|m| m.body == "hello bob").then_some(())
    })
    .await;
    bob_anemo.handle.send(MessageCommand::SendText {
        conversation: room.clone(),
        body: "hi alice".into(),
        reply_to: None,
        mentions: Vec::new(),
        thread: None,
        preview: None,
    });
    expect_timeline(&alice_anemo, "Bob's answer", &room, |messages| {
        messages
            .iter()
            .any(|m| m.body == "hi alice" && m.state != MessageState::Sending)
            .then_some(())
    })
    .await;

    // Starting a chat with Bob again opens the same one.
    alice_anemo
        .handle
        .send(AccountCommand::AddContact(bob_id.clone()));
    let again = alice_anemo
        .expect("the same chat", |e| match e {
            BackendEvent::Room(RoomEvent::ConversationReady(id)) => Some(id.clone()),
            _ => None,
        })
        .await;
    assert_eq!(again, room);

    // Carol invites Bob to a group room, and he declines.
    let mut create = create_room::v3::Request::new();
    create.name = Some("Book club".into());
    create.invite = vec![bob_id.as_str().try_into().unwrap()];
    let group = carol_client.create_room(create).await.unwrap();
    let group = ConversationId(group.room_id().to_string());
    expect_listed(
        &bob_anemo,
        "the group invitation",
        &group,
        Some(&|c| {
            c.kind == caelum_core::ConversationKind::Group
                && c.name == "Book club"
                && c.invite
                    .as_ref()
                    .is_some_and(|i| i.inviter.as_deref().is_some_and(|n| n.contains(&carol)))
        }),
    )
    .await;
    bob_anemo.handle.send(ConversationCommand::AnswerInvite {
        conversation: group.clone(),
        accept: false,
    });
    expect_listed(&bob_anemo, "the declined room gone", &group, None).await;

    // Bob leaves the direct chat; it is gone from his list.
    bob_anemo
        .handle
        .send(ConversationCommand::LeaveConversation {
            conversation: room.clone(),
            reason: None,
        });
    expect_listed(&bob_anemo, "the left chat gone", &room, None).await;

    alice_anemo.stop().await;
    bob_anemo.stop().await;
}

/// The server forgets a room the user leaves, and the one it was upgraded
/// from, so nobody can read them for the user any more.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn a_left_room_is_forgotten() {
    use matrix_sdk::ruma::api::Direction;
    use matrix_sdk::ruma::api::client::message::get_message_events;
    use matrix_sdk::ruma::api::client::room::upgrade_room;
    use matrix_sdk::ruma::{OwnedRoomId, RoomVersionId};
    let hs = homeserver();
    let alice = unique("alice");
    register(&hs, &alice).await;
    let other = OtherDevice::sign_in(&hs, &alice).await.client;
    let mut create = create_room::v3::Request::new();
    create.name = Some("Book club".into());
    create.room_version = Some(RoomVersionId::V10);
    let old = other.create_room(create).await.unwrap();
    let old = old.room_id().to_owned();
    let upgrade = upgrade_room::v3::Request::new(old.clone(), RoomVersionId::V11);
    let new = other.send(upgrade).await.unwrap().replacement_room;
    let readable = async |room: &OwnedRoomId| {
        let ask = get_message_events::v3::Request::new(room.clone(), Direction::Backward);
        other.send(ask).await.is_ok()
    };

    let anemo = Anemo::sign_in(&hs, &alice);
    let listed = ConversationId(new.to_string());
    let named = |c: &caelum_core::Conversation| c.name == "Book club";
    expect_listed(&anemo, "the room", &listed, Some(&named)).await;
    assert!(readable(&old).await && readable(&new).await);
    anemo.handle.send(ConversationCommand::LeaveConversation {
        conversation: listed.clone(),
        reason: None,
    });
    expect_listed(&anemo, "the left room gone", &listed, None).await;
    for room in [&old, &new] {
        let mut left = 20;
        while readable(room).await {
            assert!(left > 0, "{room} is still there");
            left -= 1;
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }
    anemo.stop().await;
}

/// Who may invite the user, once that is as `wanted`.
async fn expect_invite_rules(anemo: &Anemo, what: &str, wanted: InviteRules) {
    anemo
        .expect(what, |e| match e {
            BackendEvent::Account(AccountEvent::InviteRules(rules)) if *rules == wanted => Some(()),
            _ => None,
        })
        .await
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn strangers_cannot_invite_or_show_pictures_where_the_user_forbids_it() {
    let hs = homeserver();
    let (user, stranger) = (unique("user"), unique("stranger"));
    for name in [&user, &stranger] {
        register(&hs, name).await;
    }
    let stranger = OtherDevice::sign_in(&hs, &stranger).await.client;
    let from = stranger.user_id().unwrap().to_string();
    let anemo = Anemo::sign_in(&hs, &user);
    let rules = |refuse_all, refused: &[&str]| InviteRules {
        refuse_all: Some(refuse_all),
        refused: refused.iter().map(ToString::to_string).collect(),
        allowed: Vec::new(),
    };
    expect_invite_rules(&anemo, "nobody refused", rules(false, &[])).await;

    let own_id = format!("@{user}:{}", stranger.user_id().unwrap().server_name());
    let mut request = create_room::v3::Request::new();
    request.invite = vec![own_id.as_str().try_into().unwrap()];
    let room = stranger.create_room(request.clone()).await.unwrap();
    let room = ConversationId(room.room_id().to_string());
    let invited = |c: &caelum_core::Conversation| c.invite.is_some();
    expect_listed(&anemo, "the invitation", &room, Some(&invited)).await;

    // An invitation there already goes too, and comes back.
    let filter = |from: &str, filter| {
        anemo.handle.send(AccountCommand::FilterInvites {
            from: from.to_owned(),
            filter,
        })
    };
    let refuse_all = |refuse| anemo.handle.send(AccountCommand::RefuseAllInvites(refuse));
    let server = stranger.user_id().unwrap().server_name().to_string();
    filter(&from, Some(InviteFilter::Block));
    expect_listed(&anemo, "no invitation", &room, None).await;
    filter(&from, None);
    expect_listed(&anemo, "the invitation again", &room, Some(&invited)).await;
    // One from a blocked server shows if the user makes an exception.
    filter(&server, Some(InviteFilter::Block));
    expect_listed(&anemo, "none from there", &room, None).await;
    filter(&from, Some(InviteFilter::Allow));
    expect_listed(&anemo, "but theirs", &room, Some(&invited)).await;
    filter(&from, None);
    expect_listed(&anemo, "no exception", &room, None).await;
    filter(&server, None);
    expect_listed(&anemo, "all of them", &room, Some(&invited)).await;
    filter("not an address", Some(InviteFilter::Block));
    anemo
        .expect("the refusal", |e| match e {
            BackendEvent::Error(message) => Some(message.clone()),
            _ => None,
        })
        .await;

    // The server itself turns invitations down.
    refuse_all(true);
    expect_invite_rules(&anemo, "everyone refused", rules(true, &[])).await;
    assert!(stranger.create_room(request.clone()).await.is_err());
    refuse_all(false);
    expect_invite_rules(&anemo, "nobody refused again", rules(false, &[])).await;
    stranger.create_room(request).await.unwrap();

    // Pictures wait for the user in public rooms, or everywhere.
    anemo.handle.send(ConversationCommand::AnswerInvite {
        conversation: room.clone(),
        accept: true,
    });
    expect_listed(
        &anemo,
        "the joined room",
        &room,
        Some(&|c| c.invite.is_none() && !c.hides_pictures),
    )
    .await;
    let mut public = create_room::v3::Request::new();
    public.preset = Some(create_room::v3::RoomPreset::PublicChat);
    let public = stranger.create_room(public).await.unwrap();
    let public = ConversationId(public.room_id().to_string());
    anemo.handle.send(RoomCommand::Join {
        target: public.0.clone(),
        via: Vec::new(),
        reason: None,
    });
    for (show, in_private, in_public) in [
        (ShowPictures::InPrivateRooms, false, true),
        (ShowPictures::Never, true, true),
        (ShowPictures::Always, false, false),
    ] {
        let chosen = MediaPreviews {
            show,
            of_invites: false,
        };
        anemo.handle.send(AccountCommand::SetMediaPreviews(chosen));
        let hides = |room: &ConversationId, list: &[caelum_core::Conversation]| {
            list.iter()
                .find(|c| c.id == *room)
                .map(|c| c.hides_pictures)
        };
        anemo
            .expect("the pictures that wait", |e| match e {
                BackendEvent::Room(RoomEvent::ConversationsReset(list)) => {
                    let as_chosen = hides(&room, list) == Some(in_private)
                        && hides(&public, list) == Some(in_public);
                    as_chosen.then_some(())
                }
                _ => None,
            })
            .await;
    }

    // A room can be told apart from the rest, and follow it again.
    for (show, hidden) in [
        (Some(ShowPictures::Never), true),
        (Some(ShowPictures::Always), false),
        (None, false),
    ] {
        anemo.handle.send(ConversationCommand::SetShowPictures {
            conversation: room.clone(),
            show,
        });
        let chosen =
            |c: &caelum_core::Conversation| c.pictures == show && c.hides_pictures == hidden;
        expect_listed(&anemo, "the room's own choice", &room, Some(&chosen)).await;
    }
}

/// Waits for a notification from `room`, failing on any with the text
/// `unwanted`.
async fn expect_lists(anemo: &Anemo, what: &str, wanted: &[(&str, [usize; 3])]) {
    anemo
        .expect(what, |e| (lists_in(e)? == wanted).then_some(()))
        .await
}

/// The names of the lists that `event` tells of, with how many people,
/// servers and rooms are on each.
fn lists_in(event: &BackendEvent) -> Option<Vec<(&str, [usize; 3])>> {
    let BackendEvent::Account(AccountEvent::PolicyLists(lists)) = event else {
        return None;
    };
    let on = lists
        .iter()
        .map(|l| (l.name.as_str(), [l.people, l.servers, l.rooms]));
    Some(on.collect())
}

fn texts(messages: &[Message]) -> Vec<&str> {
    let texts = messages.iter().filter(|m| m.kind == MessageKind::Text);
    texts.map(|m| m.body.as_str()).collect()
}

/// Waits until the lists are as `wanted`, `room` shows the messages `shown`
/// and `listed` accepts a conversation. A new rule changes all three, and
/// they come in any order.
async fn expect_ruled(
    anemo: &Anemo,
    what: &str,
    wanted: &[(&str, [usize; 3])],
    (room, shown): (&ConversationId, &[&str]),
    listed: &dyn Fn(&caelum_core::Conversation) -> bool,
) {
    let (mut ruled, mut shows, mut lists) = (false, false, false);
    anemo
        .expect(what, |e| {
            match e {
                BackendEvent::Timeline(TimelineEvent::TimelineReset {
                    conversation,
                    messages,
                }) if conversation == room => shows = texts(messages) == shown,
                BackendEvent::Room(RoomEvent::ConversationsReset(list)) => {
                    lists = list.iter().any(listed)
                }
                e => ruled = lists_in(e).map_or(ruled, |lists| lists == wanted),
            }
            (ruled && shows && lists).then_some(())
        })
        .await
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn lists_say_whom_to_keep_away_from() {
    let hs = homeserver();
    let (user, friend, pest) = (unique("user"), unique("friend"), unique("pest"));
    for name in [&user, &friend, &pest] {
        register(&hs, name).await;
    }
    let friend = OtherDevice::sign_in(&hs, &friend).await.client;
    let pest = OtherDevice::sign_in(&hs, &pest).await.client;
    let pest_id = pest.user_id().unwrap().to_owned();
    let own_id = format!("@{user}:{}", pest_id.server_name());
    let public = |name: &str| {
        let mut request = create_room::v3::Request::new();
        request.preset = Some(create_room::v3::RoomPreset::PublicChat);
        request.name = Some(name.into());
        request
    };
    let mut request = public("Pests");
    let mut made_as = create_room::v3::CreationContent::new();
    made_as.room_type = Some(matrix_sdk::ruma::room::RoomType::Policy);
    request.creation_content = Some(matrix_sdk::ruma::serde::Raw::new(&made_as).unwrap());
    let list = friend.create_room(request).await.unwrap();
    let rule = async |kind: &str, key: &str, content: serde_json::Value| {
        let kind = format!("m.policy.rule.{kind}");
        list.send_state_event_raw(&kind, key, content)
            .await
            .unwrap();
    };
    let ban = |entity: &str, reason: &str| serde_json::json!({ "entity": entity, "recommendation": "m.ban", "reason": reason });
    rule("user", "pest", ban(pest_id.as_str(), "spam")).await;
    let square = friend.create_room(public("Square")).await.unwrap();
    let id = ConversationId(square.room_id().to_string());
    let theirs = pest.join_room_by_id(square.room_id()).await.unwrap();
    let say = async |room: &matrix_sdk::Room, body: &str| {
        let own = own_id.as_str().try_into().unwrap();
        let content =
            RoomMessageEventContent::text_plain(body).add_mentions(Mentions::with_user_ids([own]));
        room.send(content).await.unwrap();
    };
    say(&theirs, "Buy this").await;
    say(&square, "Hello").await;

    let anemo = Anemo::sign_in(&hs, &user);
    expect_lists(&anemo, "no lists", &[]).await;
    anemo.handle.send(RoomCommand::Join {
        target: id.0.clone(),
        via: Vec::new(),
        reason: None,
    });
    assert_eq!(anemo.ready("the square").await, id);
    let joined = |c: &caelum_core::Conversation| c.joined();
    expect_listed(&anemo, "the square", &id, Some(&joined)).await;
    for command in [
        ConversationCommand::OpenConversation(id.clone()),
        ConversationCommand::LoadOlder(id.clone()),
    ] {
        anemo.handle.send(command);
    }
    let shows = async |what: &str, wanted: &[&str]| {
        expect_timeline(&anemo, what, &id, |messages| {
            (texts(messages) == wanted).then_some(())
        })
        .await
    };
    shows("everyone's messages", &["Buy this", "Hello"]).await;

    // Only the room of a list can be followed.
    let follow = |list: &str, follow| {
        anemo.handle.send(AccountCommand::FollowPolicyList {
            list: list.to_owned(),
            follow,
        })
    };
    let other = friend.create_room(public("Other")).await.unwrap();
    follow(other.room_id().as_str(), true);
    let error = anemo
        .expect("that it is no list", |e| match e {
            BackendEvent::Error(message) => Some(message.clone()),
            _ => None,
        })
        .await;
    assert!(error.contains("no list in that room"), "{error}");
    let members = matrix_sdk::RoomMemberships::JOIN;
    assert_eq!(other.members(members).await.unwrap().len(), 1);

    follow(list.room_id().as_str(), true);
    let list_id = ConversationId(list.room_id().to_string());
    let is_list = |c: &caelum_core::Conversation| c.id == list_id && c.joined() && c.policy_list;
    let one = [("Pests", [1, 0, 0])];
    expect_ruled(&anemo, "the list", &one, (&id, &["Hello"]), &is_list).await;

    // What they do later is kept away too.
    say(&theirs, "Buy that").await;
    let mut invitation = create_room::v3::Request::new();
    invitation.invite = vec![own_id.as_str().try_into().unwrap()];
    let theirs_too = pest.create_room(invitation.clone()).await.unwrap();
    let unwanted = ConversationId(theirs_too.room_id().to_string());
    say(&square, "Are you there?").await;
    let told = expect_notification(&anemo, "the friend's", &id, Some("Buy that")).await;
    assert_eq!(told.text, "Are you there?");
    let wanted = friend.create_room(invitation).await.unwrap();
    let wanted = ConversationId(wanted.room_id().to_string());
    anemo
        .expect("only the friend's invitation", |e| match e {
            BackendEvent::Room(RoomEvent::ConversationsReset(list)) => {
                assert!(list.iter().all(|c| c.id != unwanted));
                list.iter().any(|c| c.id == wanted).then_some(())
            }
            _ => None,
        })
        .await;

    // Nor does it count, or stand for the room in the list.
    say(&theirs, "Buy it now").await;

    // The list grows, and the sync brings it.
    rule("room", "other", ban(other.room_id().as_str(), "worse spam")).await;
    expect_lists(&anemo, "one more rule", &[("Pests", [1, 0, 1])]).await;
    say(&square, "Hello?").await;
    let two_of_the_friends = |c: &caelum_core::Conversation| {
        assert!(c.unread <= 2 && c.mentions <= 2, "{c:?}");
        let last = c.last_message.as_deref().unwrap_or_default();
        c.unread == 2 && c.mentions == 2 && last.ends_with("Hello?")
    };
    let what = "what the friend wrote";
    expect_listed(&anemo, what, &id, Some(&two_of_the_friends)).await;
    anemo.handle.send(RoomCommand::PreviewRoom {
        target: other.room_id().to_string(),
        via: Vec::new(),
    });
    let warning = anemo
        .expect("the warning", |e| match e {
            BackendEvent::Room(RoomEvent::RoomPreview { result, .. }) => {
                Some(result.as_ref().unwrap().warning.clone())
            }
            _ => None,
        })
        .await;
    assert!(warning.is_some_and(|w| w.contains("worse spam")));

    // It holds from the start of the next session on.
    let (dir, account) = anemo.stop_keeping_data().await;
    let anemo = Anemo::restore(dir, account);
    let first = anemo
        .expect("what it knew", |e| match e {
            BackendEvent::Account(AccountEvent::PolicyLists(lists)) => Some(lists.len()),
            _ => None,
        })
        .await;
    assert_eq!(first, 1);
    for command in [
        ConversationCommand::OpenConversation(id.clone()),
        ConversationCommand::LoadOlder(id.clone()),
    ] {
        anemo.handle.send(command);
    }
    let shows = async |what: &str, wanted: &[&str]| {
        expect_timeline(&anemo, what, &id, |messages| {
            (texts(messages) == wanted).then_some(())
        })
        .await
    };
    let others = ["Hello", "Are you there?", "Hello?"];
    shows("the others' messages again", &others).await;
    let hello = square.latest_event().event_id().expect("the last message");
    let mut reply = RoomMessageEventContent::text_plain("Buy here");
    reply.relates_to = Some(Relation::Thread(Thread::without_fallback(hello)));
    theirs.send(reply).await.unwrap();
    say(&theirs, "Last offer").await;
    expect_listed(&anemo, what, &id, Some(&two_of_the_friends)).await;
    rule("user", "pest", serde_json::json!({})).await;
    let all = [
        "Buy this",
        "Hello",
        "Buy that",
        "Are you there?",
        "Buy it now",
        "Hello?",
        "Last offer",
    ];
    let everyones = |c: &caelum_core::Conversation| {
        let last = c.last_message.as_deref().unwrap_or_default();
        let unread = c.unread == 6 && c.thread_unread.len() == 1;
        c.id == id && unread && last.ends_with("Last offer")
    };
    let what = "all messages, once the rule is taken back";
    let left = [("Pests", [0, 0, 1])];
    expect_ruled(&anemo, what, &left, (&id, &all), &everyones).await;
    anemo.handle.send(AccountCommand::FollowPolicyList {
        list: list_id.0,
        follow: false,
    });
    expect_lists(&anemo, "no lists again", &[]).await;
}

/// Waits for the room's member list with someone `want` accepts.
async fn expect_member(
    anemo: &Anemo,
    what: &str,
    room: &ConversationId,
    user: &str,
    want: impl Fn(Option<&caelum_core::Member>) -> bool,
) {
    anemo
        .expect(what, |e| match e {
            BackendEvent::Room(RoomEvent::Members {
                conversation,
                members,
            }) if conversation == room && want(members.iter().find(|m| m.id == user)) => Some(()),
            _ => None,
        })
        .await
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn asking_to_join_a_room() {
    use caelum_core::{JoinRule, Membership};
    let hs = homeserver();
    let alice = unique("alice");
    let bob = unique("bob");
    let carol = unique("carol");
    for user in [&alice, &bob, &carol] {
        register(&hs, user).await;
    }
    let server = hs_name(&hs).await;
    let bob_id = format!("@{bob}:{server}");
    let carol_id = format!("@{carol}:{server}");
    let alice_anemo = Anemo::sign_in(&hs, &alice);
    let bob_anemo = Anemo::sign_in(&hs, &bob);
    let carol_anemo = Anemo::sign_in(&hs, &carol);

    // Alice's room takes invitations only: joining it fails, and asks
    // nothing of her.
    alice_anemo.handle.send(RoomCommand::CreateRoom {
        name: "Workshop".into(),
        private: true,
        invite: vec![],
        space: None,
    });
    let room = alice_anemo
        .expect("the new room", |e| match e {
            BackendEvent::Room(RoomEvent::ConversationReady(id)) => Some(id.clone()),
            _ => None,
        })
        .await;
    alice_anemo
        .handle
        .send(ConversationCommand::OpenConversation(room.clone()));
    bob_anemo.handle.send(RoomCommand::Join {
        target: room.0.clone(),
        via: Vec::new(),
        reason: None,
    });
    bob_anemo
        .expect("the join refused", |e| match e {
            BackendEvent::Room(RoomEvent::NotReady(_)) => Some(()),
            BackendEvent::Done(done) => panic!("asked to join an invite-only room: {done}"),
            _ => None,
        })
        .await;

    // Once it takes requests, joining asks to join; the room is listed,
    // waiting, and Alice sees the request.
    alice_anemo.handle.send(RoomCommand::SetJoinRule {
        conversation: room.clone(),
        rule: JoinRule::Knock,
        spaces: Vec::new(),
    });
    expect_details(&alice_anemo, "requests to join", &room, |d| {
        d.room
            .as_ref()
            .is_some_and(|r| r.join_rule == JoinRule::Knock)
    })
    .await;
    bob_anemo.handle.send(RoomCommand::Join {
        target: room.0.clone(),
        via: Vec::new(),
        reason: Some("I have the tools".into()),
    });
    bob_anemo
        .expect("asked to join", |e| match e {
            BackendEvent::Done(done) if done.starts_with("Asked to join") => Some(()),
            BackendEvent::Room(RoomEvent::NotReady(e)) => panic!("asking to join: {e}"),
            _ => None,
        })
        .await;
    expect_listed(
        &bob_anemo,
        "the room waiting",
        &room,
        Some(&|c| c.knocked && c.invite.is_none()),
    )
    .await;
    alice_anemo
        .handle
        .send(RoomCommand::ListMembers(room.clone()));
    expect_member(&alice_anemo, "Bob asking", &room, &bob_id, |m| {
        m.is_some_and(|m| {
            m.membership == Membership::Knocking && m.reason.as_deref() == Some("I have the tools")
        })
    })
    .await;

    // Alice lets him in: he is invited, and joins.
    alice_anemo.handle.send(RoomCommand::Invite {
        conversation: room.clone(),
        address: bob_id.clone(),
        reason: Some("Bring them along".into()),
    });
    expect_member(&alice_anemo, "Bob invited", &room, &bob_id, |m| {
        m.is_some_and(|m| m.membership == Membership::Invited)
    })
    .await;
    expect_listed(
        &bob_anemo,
        "Bob's invitation",
        &room,
        Some(&|c| {
            let reason = c.invite.as_ref().and_then(|i| i.reason.as_deref());
            !c.knocked && reason == Some("Bring them along")
        }),
    )
    .await;
    bob_anemo.handle.send(ConversationCommand::AnswerInvite {
        conversation: room.clone(),
        accept: true,
    });
    bob_anemo
        .expect("Bob joined", |e| match e {
            BackendEvent::Room(RoomEvent::ConversationReady(id)) if *id == room => Some(()),
            _ => None,
        })
        .await;

    // Carol asks too, and Alice declines: the room leaves her list.
    carol_anemo.handle.send(RoomCommand::Join {
        target: room.0.clone(),
        via: Vec::new(),
        reason: None,
    });
    expect_listed(&carol_anemo, "Carol waiting", &room, Some(&|c| c.knocked)).await;
    alice_anemo
        .handle
        .send(RoomCommand::ListMembers(room.clone()));
    expect_member(&alice_anemo, "Carol asking", &room, &carol_id, |m| {
        m.is_some_and(|m| m.membership == Membership::Knocking)
    })
    .await;
    alice_anemo.handle.send(RoomCommand::Kick {
        conversation: room.clone(),
        user: carol_id.clone(),
        reason: None,
    });
    expect_member(&alice_anemo, "Carol declined", &room, &carol_id, |m| {
        m.is_none()
    })
    .await;
    expect_listed(&carol_anemo, "Carol's request gone", &room, None).await;

    // Asking again, and taking the request back, leaves no room either.
    carol_anemo.handle.send(RoomCommand::Join {
        target: room.0.clone(),
        via: Vec::new(),
        reason: None,
    });
    expect_listed(
        &carol_anemo,
        "Carol waiting again",
        &room,
        Some(&|c| c.knocked),
    )
    .await;
    carol_anemo
        .handle
        .send(ConversationCommand::LeaveConversation {
            conversation: room.clone(),
            reason: None,
        });
    expect_listed(&carol_anemo, "Carol's request taken back", &room, None).await;

    // Bob leaves, and says why.
    bob_anemo
        .handle
        .send(ConversationCommand::LeaveConversation {
            conversation: room.clone(),
            reason: Some("Too dusty".into()),
        });
    expect_listed(&bob_anemo, "the room left", &room, None).await;
    let left = expect_timeline(&alice_anemo, "Bob leaving", &room, |messages| {
        let changes = messages.iter().filter(|m| m.kind == MessageKind::Change);
        let mut words = changes.map(|m| m.body.clone());
        words.find(|words| words.contains("Too dusty"))
    })
    .await;
    assert!(left.contains("left"), "{left}");

    for anemo in [alice_anemo, bob_anemo, carol_anemo] {
        anemo.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn rooms_are_filed_marked_unread_and_pinned() {
    use caelum_core::ConversationTag;
    let hs = homeserver();
    let alice = unique("alice");
    register(&hs, &alice).await;
    let anemo = Anemo::sign_in(&hs, &alice);
    anemo.handle.send(RoomCommand::CreateRoom {
        name: "Notes".into(),
        private: false,
        invite: Vec::new(),
        space: None,
    });
    let room = anemo.ready("the new room").await;
    expect_listed(&anemo, "the room", &room, Some(&|c| !c.favourite)).await;

    let tag = |tag, on| {
        BackendCommand::Conversation(ConversationCommand::SetTag {
            conversation: room.clone(),
            tag,
            on,
        })
    };
    anemo.handle.send(tag(ConversationTag::Favourite, true));
    expect_listed(&anemo, "a favourite", &room, Some(&|c| c.favourite)).await;
    anemo
        .handle
        .send(tag(ConversationTag::User("Work".into()), true));
    expect_listed(
        &anemo,
        "in Work",
        &room,
        Some(&|c| c.tags == ["Work"] && c.favourite),
    )
    .await;
    // Low priority and favourite exclude each other.
    anemo.handle.send(tag(ConversationTag::LowPriority, true));
    expect_listed(
        &anemo,
        "low priority",
        &room,
        Some(&|c| c.low_priority && !c.favourite),
    )
    .await;
    anemo
        .handle
        .send(tag(ConversationTag::User("Work".into()), false));
    expect_listed(&anemo, "out of Work", &room, Some(&|c| c.tags.is_empty())).await;

    anemo.handle.send(ConversationCommand::SetMarkedUnread {
        conversation: room.clone(),
        unread: true,
    });
    expect_listed(&anemo, "marked unread", &room, Some(&|c| c.marked_unread)).await;
    // Reading it clears the mark.
    anemo
        .handle
        .send(ConversationCommand::OpenConversation(room.clone()));
    anemo
        .handle
        .send(ConversationCommand::MarkRead(room.clone()));
    expect_listed(&anemo, "read again", &room, Some(&|c| !c.marked_unread)).await;

    anemo.handle.send(MessageCommand::SendText {
        conversation: room.clone(),
        body: "pin me".into(),
        reply_to: None,
        mentions: Vec::new(),
        thread: None,
        preview: None,
    });
    let event_id = expect_timeline(&anemo, "the sent message", &room, |messages| {
        messages
            .iter()
            .find(|m| m.body == "pin me")
            .and_then(|m| m.event_id.clone())
    })
    .await;
    expect_details(
        &anemo,
        "the right to pin",
        &room,
        room_settings(|r| r.can_pin && r.pinned.is_empty()),
    )
    .await;
    anemo.handle.send(RoomCommand::SetPinned {
        conversation: room.clone(),
        event_id: event_id.clone(),
        pinned: true,
    });
    expect_details(
        &anemo,
        "pinned",
        &room,
        room_settings(|r| r.pinned == [event_id.clone()]),
    )
    .await;
    anemo
        .expect("the pinned message", |e| match e {
            BackendEvent::Room(RoomEvent::Pinned {
                conversation,
                messages,
            }) if *conversation == room && messages.iter().any(|m| m.body == "pin me") => Some(()),
            _ => None,
        })
        .await;
    anemo.handle.send(RoomCommand::SetPinned {
        conversation: room.clone(),
        event_id,
        pinned: false,
    });
    expect_details(
        &anemo,
        "unpinned",
        &room,
        room_settings(|r| r.pinned.is_empty()),
    )
    .await;
    anemo.stop().await;
}

/// What the server keeps pinned in the room it writes to the user in shows
/// while that room is closed. Here a friend plays the server, and another
/// device of the user tags the room as the server would.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn pinned_server_notices_show_outside_their_room() {
    use matrix_sdk::ruma::events::room::message::{
        RoomMessageEventContent, ServerNoticeMessageEventContent, ServerNoticeType,
    };
    use matrix_sdk::ruma::events::room::pinned_events::RoomPinnedEventsEventContent;
    use matrix_sdk::ruma::events::tag::{TagInfo, TagName};

    let hs = homeserver();
    let me = unique("me");
    let server = unique("server");
    register(&hs, &me).await;
    register(&hs, &server).await;
    let mine = OtherDevice::sign_in(&hs, &me).await;
    let server = OtherDevice::sign_in(&hs, &server).await;
    let mut create = create_room::v3::Request::new();
    create.name = Some("Server Notices".into());
    create.invite = vec![mine.client.user_id().unwrap().to_owned()];
    let room = server.client.create_room(create).await.unwrap();
    let id = ConversationId(room.room_id().to_string());
    let there = mine.client.join_room_by_id(room.room_id()).await.unwrap();

    let anemo = Anemo::sign_in(&hs, &me);
    expect_listed(&anemo, "a room like others", &id, Some(&|c| !c.from_server)).await;
    let mut full = ServerNoticeMessageEventContent::new(
        "The server is full".into(),
        ServerNoticeType::UsageLimitReached,
    );
    full.admin_contact = Some("mailto:admin@example.org".into());
    let full = RoomMessageEventContent::new(MessageType::ServerNotice(full));
    let full = room.send(full).await.unwrap().response.event_id;
    let rules = RoomMessageEventContent::text_plain("The rules");
    let rules = room.send(rules).await.unwrap().response.event_id;
    let pin = async |pinned: Vec<matrix_sdk::ruma::OwnedEventId>| {
        room.send_state_event(RoomPinnedEventsEventContent::new(pinned))
            .await
            .unwrap();
    };
    pin(vec![full.clone(), rules.clone()]).await;
    let expect_notices = async |what: &str, want: &[&str]| {
        anemo
            .expect(what, |e| match e {
                BackendEvent::Room(RoomEvent::ServerNotices {
                    conversation,
                    messages,
                }) if *conversation == id
                    && messages
                        .iter()
                        .map(|m| m.body.as_str())
                        .eq(want.iter().copied()) =>
                {
                    Some(messages.first().and_then(|m| m.event_id.clone()))
                }
                _ => None,
            })
            .await
    };

    there
        .set_tag(TagName::ServerNotice, TagInfo::new())
        .await
        .unwrap();
    expect_listed(&anemo, "the server's room", &id, Some(&|c| c.from_server)).await;
    // Not the rules: they are pinned as in any room.
    let shown = expect_notices("the pinned notice", &["The server is full"]).await;
    assert_eq!(shown, Some(full.to_string()));
    pin(vec![rules]).await;
    expect_notices("nothing once it is unpinned", &[]).await;
    pin(vec![full]).await;
    expect_notices("the notice again", &["The server is full"]).await;
    anemo.stop().await;

    // With the next start it is there again, without the room being opened.
    let anemo = Anemo::sign_in(&hs, &me);
    anemo
        .expect("the notice from the start", |e| match e {
            BackendEvent::Room(RoomEvent::ServerNotices { messages, .. }) => {
                (messages.len() == 1).then_some(())
            }
            _ => None,
        })
        .await;
    there.remove_tag(TagName::ServerNotice).await.unwrap();
    anemo
        .expect("no notice of a room like others", |e| match e {
            BackendEvent::Room(RoomEvent::ServerNotices { messages, .. }) => {
                messages.is_empty().then_some(())
            }
            _ => None,
        })
        .await;
    anemo.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER, which is bridged to a network (bridge.py)"]
async fn rooms_of_a_bridged_network_are_found_and_joined() {
    use caelum_core::{DirectoryNetwork, SpaceChild};
    let hs = homeserver();
    let user = unique("bridged");
    register(&hs, &user).await;
    let anemo = Anemo::sign_in(&hs, &user);
    async fn list(anemo: &Anemo, query: &str, network: &DirectoryNetwork) -> Vec<SpaceChild> {
        anemo.handle.send(RoomCommand::ListPublicRooms {
            server: None,
            query: query.into(),
            network: network.clone(),
            more: false,
        });
        anemo
            .expect("the rooms of a network", |e| match e {
                BackendEvent::Room(RoomEvent::PublicRooms {
                    query: q,
                    network: n,
                    rooms,
                    error,
                    ..
                }) if q == query && n == network => {
                    assert_eq!(*error, None);
                    Some(rooms.clone())
                }
                _ => None,
            })
            .await
    }

    // Opening the directory tells which networks there are.
    let channel = format!("#{}", unique("town"));
    anemo.handle.send(RoomCommand::ListPublicRooms {
        server: None,
        query: channel.clone(),
        network: DirectoryNetwork::Own,
        more: false,
    });
    let town = anemo
        .expect("the networks", |e| match e {
            BackendEvent::Room(RoomEvent::Networks(networks)) => Some(networks.clone()),
            _ => None,
        })
        .await;
    assert_eq!(town.len(), 1);
    assert_eq!(town[0].name, "Town Chat");
    assert_eq!(town[0].example.as_deref(), Some("#channel"));
    let town = DirectoryNetwork::Bridged(town[0].id.clone());

    // The bridge knows a channel that nobody here was in yet.
    let found = list(&anemo, &channel, &town).await;
    let alias = format!("#bridged_{channel}:localhost");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].name, channel);
    assert_eq!(found[0].alias.as_ref(), Some(&alias));
    assert!(!found[0].joined);
    // Words that name none find none.
    assert_eq!(list(&anemo, "no channel", &town).await, []);

    anemo.handle.send(RoomCommand::Join {
        target: alias.clone(),
        via: Vec::new(),
        reason: None,
    });
    let room = anemo.ready("the channel").await;
    // From now on it is in the list, once, and not among the server's own.
    let found = list(&anemo, &channel, &town).await;
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].id, room);
    assert!(found[0].joined && found[0].members > 0);
    let all = list(&anemo, &channel, &DirectoryNetwork::All).await;
    assert!(all.iter().any(|found| found.id == room));
    let own = list(&anemo, &channel, &DirectoryNetwork::Own).await;
    assert!(own.iter().all(|found| found.id != room));
    anemo.stop().await;
}
