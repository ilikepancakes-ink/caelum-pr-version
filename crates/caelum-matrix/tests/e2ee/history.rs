// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Reading back: how far, from a day on, in threads, and by searching.

use std::time::Duration;

use caelum_core::{
    AccountCommand, AccountEvent, BackendEvent, ConversationCommand, ConversationId, DeviceTrust,
    EncryptionCommand, Message, MessageCommand, MessageKind, MessageState, RecoveryStatus,
    RoomCommand, RoomEvent, ThreadCommand, TimelineEvent,
};
use matrix_sdk::room::MessagesOptions;
use matrix_sdk::ruma::api::client::receipt::create_receipt::v3::ReceiptType;
use matrix_sdk::ruma::api::client::room::create_room;
use matrix_sdk::ruma::events::receipt::ReceiptThread;
use matrix_sdk::ruma::events::relation::Thread;
use matrix_sdk::ruma::events::room::message::{Relation, RoomMessageEventContent};
use matrix_sdk::ruma::events::{
    AnySyncMessageLikeEvent, AnySyncTimelineEvent, Mentions, SyncMessageLikeEvent,
};

use crate::common::{STEP, in_front_of};
use crate::support::{
    Anemo, OtherDevice, expect_details, expect_listed, expect_recovery_key, expect_thread,
    expect_timeline, homeserver, register, room_settings, unique,
};

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn a_room_without_messages_reaches_the_start_of_history() {
    let hs = homeserver();
    let user = unique("history");
    register(&hs, &user).await;
    let other = OtherDevice::sign_in(&hs, &user).await;
    let room = other
        .client
        .create_room(Default::default())
        .await
        .unwrap()
        .room_id()
        .to_owned();
    let id = ConversationId(room.to_string());

    let anemo = Anemo::sign_in(&hs, &user);
    anemo
        .expect("the room", |e| match e {
            BackendEvent::Room(RoomEvent::ConversationsReset(list))
                if list.iter().any(|c| c.id == id) =>
            {
                Some(())
            }
            BackendEvent::Room(RoomEvent::ConversationUpserted(c)) if c.id == id => Some(()),
            _ => None,
        })
        .await;
    anemo
        .handle
        .send(ConversationCommand::OpenConversation(id.clone()));
    anemo
        .handle
        .send(ConversationCommand::LoadOlder(id.clone()));
    anemo
        .expect("start of history", |e| match e {
            BackendEvent::Timeline(TimelineEvent::HistoryExhausted(c)) if *c == id => Some(()),
            BackendEvent::Timeline(TimelineEvent::TimelineReset {
                conversation,
                messages,
            }) if *conversation == id => {
                assert!(
                    messages.iter().all(|m| m.kind == MessageKind::Change),
                    "the room has no messages"
                );
                None
            }
            _ => None,
        })
        .await;
    anemo.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn what_was_read_is_known_on_all_devices() {
    use matrix_sdk::ruma::events::fully_read::FullyReadEventContent;
    let hs = homeserver();
    let (user, friend) = (unique("user"), unique("friend"));
    for name in [&user, &friend] {
        register(&hs, name).await;
    }
    let friend = OtherDevice::sign_in(&hs, &friend).await.client;
    let other = OtherDevice::sign_in(&hs, &user).await.client;
    let mut request = create_room::v3::Request::new();
    request.invite = vec![other.user_id().unwrap().to_owned()];
    let room = friend.create_room(request).await.unwrap();
    let id = ConversationId(room.room_id().to_string());
    let there = other.join_room_by_id(room.room_id()).await.unwrap();
    let mut sent = Vec::new();
    for body in ["one", "two", "three"] {
        let content = RoomMessageEventContent::text_plain(body);
        sent.push(room.send(content).await.unwrap().response.event_id);
    }
    there
        .send_single_receipt(
            ReceiptType::FullyRead,
            ReceiptThread::Unthreaded,
            sent[1].clone(),
        )
        .await
        .unwrap();

    let anemo = Anemo::sign_in(&hs, &user);
    expect_listed(&anemo, "the room", &id, Some(&|c| c.invite.is_none())).await;
    anemo
        .handle
        .send(ConversationCommand::OpenConversation(id.clone()));
    let read = anemo
        .expect("how far it was read", |e| match e {
            BackendEvent::Timeline(TimelineEvent::ReadUpTo {
                conversation,
                thread: None,
                event_id,
            }) if *conversation == id => Some(event_id.clone()),
            _ => None,
        })
        .await;
    assert_eq!(read.as_deref(), Some(sent[1].as_str()));

    // Reading on goes to the other device.
    expect_timeline(&anemo, "the newest", &id, |messages| {
        messages.iter().find(|m| m.body == "three").map(|_| ())
    })
    .await;
    anemo.handle.send(ConversationCommand::MarkRead(id.clone()));
    tokio::time::timeout(STEP, async {
        loop {
            let marker = there.account_data_static::<FullyReadEventContent>().await;
            let marker = marker.unwrap().map(|raw| raw.deserialize().unwrap());
            if marker.is_some_and(|marker| marker.content.event_id == sent[2]) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    })
    .await
    .expect("the marker moves");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn a_room_shows_its_messages_from_a_day_on() {
    let hs = homeserver();
    let (user, friend) = (unique("user"), unique("friend"));
    for name in [&user, &friend] {
        register(&hs, name).await;
    }
    let friend = OtherDevice::sign_in(&hs, &friend).await.client;
    let mut request = create_room::v3::Request::new();
    request.preset = Some(create_room::v3::RoomPreset::PublicChat);
    let room = friend.create_room(request).await.unwrap();
    let id = ConversationId(room.room_id().to_string());
    let say = async |body: String| {
        let content = RoomMessageEventContent::text_plain(body);
        room.send(content).await.unwrap().response.event_id
    };
    for n in 0..60 {
        say(format!("before {n}")).await;
    }
    tokio::time::sleep(Duration::from_millis(50)).await;
    let from_ms = caelum_core::now_ms();
    tokio::time::sleep(Duration::from_millis(50)).await;
    for n in 0..60 {
        say(format!("after {n}")).await;
    }

    let anemo = Anemo::sign_in(&hs, &user);
    anemo.handle.send(RoomCommand::Join {
        target: id.0.clone(),
        via: Vec::new(),
        reason: None,
    });
    let joined = |c: &caelum_core::Conversation| c.invite.is_none();
    expect_listed(&anemo, "the room", &id, Some(&joined)).await;
    anemo
        .handle
        .send(ConversationCommand::OpenConversation(id.clone()));
    let bodies = |messages: &[Message]| -> Vec<String> {
        let texts = messages.iter().filter(|m| m.kind != MessageKind::Change);
        texts.map(|m| m.body.clone()).collect()
    };
    let expect = async |what: &str, want: &dyn Fn(&[Message]) -> bool| {
        anemo
            .expect(what, |e| match e {
                BackendEvent::Timeline(TimelineEvent::PastReset {
                    conversation,
                    thread: None,
                    from_ms: from,
                    messages,
                }) if *conversation == id && *from == from_ms && want(messages) => {
                    Some(messages.clone())
                }
                _ => None,
            })
            .await
    };
    let page = async |older: bool| {
        anemo.handle.send(ConversationCommand::LoadPast {
            conversation: id.clone(),
            thread: None,
            older,
        });
        anemo
            .expect("a page", |e| match e {
                BackendEvent::Timeline(TimelineEvent::PastPage {
                    older: which,
                    end,
                    error,
                    ..
                }) if *which == older => {
                    assert_eq!(*error, None);
                    Some(*end)
                }
                _ => None,
            })
            .await
    };

    let conversation = id.clone();
    anemo.handle.send(ConversationCommand::OpenPast {
        conversation,
        thread: None,
        from_ms,
    });
    let shown = expect("that day", &|messages| !messages.is_empty()).await;
    let around = bodies(&shown);
    assert!(around.contains(&"before 59".into()), "{around:?}");
    assert!(around.contains(&"after 0".into()), "{around:?}");
    assert!(!around.contains(&"after 59".into()), "{around:?}");
    let first = shown.iter().find(|m| m.timestamp_ms >= from_ms).unwrap();
    assert_eq!(first.body, "after 0");

    // What is there can be acted on as elsewhere.
    anemo.handle.send(MessageCommand::ToggleReaction {
        conversation: id.clone(),
        message_id: first.id.clone(),
        key: "👍".into(),
    });
    expect("a reaction", &|messages| {
        let first = messages.iter().find(|m| m.id == first.id);
        first.is_some_and(|m| m.reactions.len() == 1)
    })
    .await;

    // On to the newest, and back to the oldest.
    let mut pages = 0;
    while !page(false).await {
        pages += 1;
        assert!(pages < 20, "the newest are never reached");
    }
    pages = 0;
    while !page(true).await {
        pages += 1;
        assert!(pages < 20, "the oldest are never reached");
    }
    anemo.handle.send(MessageCommand::ToggleReaction {
        conversation: id.clone(),
        message_id: first.id.clone(),
        key: "🎉".into(),
    });
    let all = expect("all of them", &|messages| {
        messages.iter().any(|m| m.reactions.len() == 2)
    })
    .await;
    let expected = ["before", "after"].map(|when| (0..60).map(move |n| format!("{when} {n}")));
    assert_eq!(
        bodies(&all),
        expected.into_iter().flatten().collect::<Vec<_>>()
    );

    // A day nobody wrote on, nor after it.
    let later = caelum_core::now_ms() + 86_400_000;
    anemo.handle.send(ConversationCommand::OpenPast {
        conversation: id.clone(),
        thread: None,
        from_ms: later,
    });
    let reason = anemo
        .expect("nothing there", |e| match e {
            BackendEvent::Timeline(TimelineEvent::PastFailed {
                from_ms, reason, ..
            }) if *from_ms == later => Some(reason.clone()),
            _ => None,
        })
        .await;
    assert_eq!(reason, "There are no messages from that day on.");
}

/// A thread says how far it was read as it opens, and shows its replies from a
/// day on, among many messages of the room.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn a_thread_shows_its_replies_from_a_day_on() {
    let hs = homeserver();
    let (user, friend) = (unique("user"), unique("friend"));
    for name in [&user, &friend] {
        register(&hs, name).await;
    }
    let friend = OtherDevice::sign_in(&hs, &friend).await.client;
    let there = OtherDevice::sign_in(&hs, &user).await.client;
    let mut request = create_room::v3::Request::new();
    request.preset = Some(create_room::v3::RoomPreset::PublicChat);
    let room = friend.create_room(request).await.unwrap();
    let id = ConversationId(room.room_id().to_string());
    let theirs = there.join_room_by_id(room.room_id()).await.unwrap();
    let say = async |body: String, root: Option<&matrix_sdk::ruma::OwnedEventId>| {
        let mut content = RoomMessageEventContent::text_plain(body);
        content.relates_to =
            root.map(|root| Relation::Thread(Thread::plain(root.clone(), root.clone())));
        room.send(content).await.unwrap().response.event_id
    };
    let root = say("a topic".into(), None).await;
    let mut replies = Vec::new();
    for n in 0..30 {
        replies.push(say(format!("before {n}"), Some(&root)).await);
    }
    tokio::time::sleep(Duration::from_millis(50)).await;
    let from_ms = caelum_core::now_ms();
    tokio::time::sleep(Duration::from_millis(50)).await;
    // More than what loads around a message.
    for n in 0..50 {
        say(format!("beside {n}"), None).await;
    }
    for n in 0..30 {
        replies.push(say(format!("after {n}"), Some(&root)).await);
    }
    // They read some of it on another device.
    theirs
        .send_single_receipt(
            ReceiptType::Read,
            ReceiptThread::Thread(root.clone()),
            replies[57].clone(),
        )
        .await
        .unwrap();

    let anemo = Anemo::sign_in(&hs, &user);
    expect_listed(&anemo, "the room", &id, Some(&|c| c.invite.is_none())).await;
    anemo
        .handle
        .send(ConversationCommand::OpenConversation(id.clone()));
    let thread = Some(root.to_string());
    anemo.handle.send(ThreadCommand::OpenThread {
        conversation: id.clone(),
        root: root.to_string(),
    });
    let read = anemo
        .expect("how far the thread was read", |e| match e {
            BackendEvent::Timeline(TimelineEvent::ReadUpTo {
                conversation,
                thread: Some(of),
                event_id,
            }) if *conversation == id && *of == root => Some(event_id.clone()),
            _ => None,
        })
        .await;
    assert_eq!(read.as_deref(), Some(replies[57].as_str()));

    let open = |from_ms| {
        anemo.handle.send(ConversationCommand::OpenPast {
            conversation: id.clone(),
            thread: thread.clone(),
            from_ms,
        })
    };
    let shown = async |what: &str, want: &dyn Fn(&[Message]) -> bool| {
        anemo
            .expect(what, |e| match e {
                BackendEvent::Timeline(TimelineEvent::PastReset {
                    thread: of,
                    messages,
                    ..
                }) if *of == thread && want(messages) => Some(messages.clone()),
                _ => None,
            })
            .await
    };
    open(from_ms);
    let messages = shown("that day", &|messages| {
        let has = |body: &str| messages.iter().any(|m| m.body == body);
        has("before 29") && has("after 0")
    })
    .await;
    let bodies: Vec<&str> = messages.iter().map(|m| m.body.as_str()).collect();
    assert!(
        !bodies.iter().any(|b| b.starts_with("beside")),
        "{bodies:?}"
    );
    let first = messages.iter().find(|m| m.timestamp_ms >= from_ms).unwrap();
    assert_eq!(first.body, "after 0");

    // What is there can be acted on, and the rest loads.
    anemo.handle.send(MessageCommand::ToggleReaction {
        conversation: id.clone(),
        message_id: first.id.clone(),
        key: "👍".into(),
    });
    for older in [false, true] {
        let mut pages = 0;
        loop {
            anemo.handle.send(ConversationCommand::LoadPast {
                conversation: id.clone(),
                thread: thread.clone(),
                older,
            });
            let end = anemo
                .expect("a page", |e| match e {
                    BackendEvent::Timeline(TimelineEvent::PastPage {
                        thread: of,
                        older: which,
                        end,
                        error,
                        ..
                    }) if *of == thread && *which == older => {
                        assert_eq!(*error, None);
                        Some(*end)
                    }
                    _ => None,
                })
                .await;
            if end {
                break;
            }
            pages += 1;
            assert!(pages < 20, "the end is never reached");
        }
    }
    anemo.handle.send(MessageCommand::ToggleReaction {
        conversation: id.clone(),
        message_id: first.id.clone(),
        key: "🎉".into(),
    });
    let all = shown("all of it", &|messages| {
        messages.iter().any(|m| m.reactions.len() == 2)
    })
    .await;
    let expected = ["before", "after"].map(|when| (0..30).map(move |n| format!("{when} {n}")));
    let expected = ["a topic".to_owned()]
        .into_iter()
        .chain(expected.into_iter().flatten());
    let bodies: Vec<String> = all.iter().map(|m| m.body.clone()).collect();
    assert_eq!(bodies, expected.collect::<Vec<_>>());

    // The room went on, and the thread did not. What the room has first from
    // then on may come right after a reply, or after something else.
    for (reply, beside) in [(false, "beside 50"), (true, "beside 51")] {
        if reply {
            say("after 30".into(), Some(&root)).await;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        let later = caelum_core::now_ms();
        tokio::time::sleep(Duration::from_millis(50)).await;
        say(beside.into(), None).await;
        open(later);
        let reason = anemo
            .expect("nothing there", |e| match e {
                BackendEvent::Timeline(TimelineEvent::PastFailed {
                    thread: of,
                    from_ms,
                    reason,
                    ..
                }) if *of == thread && *from_ms == later => Some(reason.clone()),
                _ => None,
            })
            .await;
        assert_eq!(
            reason, "There are no messages from that day on.",
            "{beside}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn threads_keep_their_replies_apart() {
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
    expect_listed(&anemo, "joined", &id, Some(&|c| c.invite.is_none())).await;
    let root_event = room
        .send(RoomMessageEventContent::text_plain("a topic"))
        .await
        .unwrap()
        .response
        .event_id;
    let mut in_thread =
        RoomMessageEventContent::text_plain("first reply").add_mentions(Mentions::with_user_ids([
            my_id.as_str().try_into().unwrap(),
        ]));
    in_thread.relates_to = Some(Relation::Thread(Thread::plain(
        root_event.clone(),
        root_event.clone(),
    )));
    room.send(in_thread).await.unwrap();
    let mut notified = false;
    let mut counted = false;
    anemo
        .expect("a counted and notified thread reply", |event| {
            match event {
                BackendEvent::Notify(n) if n.text == "first reply" => {
                    assert_eq!(n.thread.as_deref(), Some(root_event.as_str()));
                    notified = true;
                }
                BackendEvent::Room(RoomEvent::ConversationsReset(list)) => {
                    counted |= list.iter().any(|c| {
                        c.id == id
                            && c.unread >= 1
                            && c.thread_unread.get(root_event.as_str()) == Some(&1)
                    });
                }
                _ => {}
            }
            (notified && counted).then_some(())
        })
        .await;

    let (dir, account) = anemo.stop_keeping_data().await;
    let anemo = Anemo::restore(dir, account);
    anemo
        .expect("unread thread after restart", |event| match event {
            BackendEvent::Room(RoomEvent::ConversationsReset(list))
                if list.iter().any(|c| {
                    c.id == id && c.thread_unread.get(root_event.as_str()) == Some(&1)
                }) =>
            {
                Some(())
            }
            _ => None,
        })
        .await;
    anemo.handle.send(ThreadCommand::ListThreads {
        conversation: id.clone(),
        more: false,
    });
    anemo
        .expect("a list including the topic", |e| match e {
            BackendEvent::Timeline(TimelineEvent::ThreadList { entries, error, .. }) => {
                assert!(error.is_none(), "{error:?}");
                assert_eq!(entries[0].root, root_event.as_str());
                assert_eq!(entries[0].body, "a topic");
                assert_eq!(entries[0].summary.replies, 1);
                Some(())
            }
            _ => None,
        })
        .await;
    anemo
        .handle
        .send(ConversationCommand::OpenConversation(id.clone()));

    // The room's timeline shows the thread on its first message, not the
    // reply.
    let root = expect_timeline(&anemo, "the thread's summary", &id, |messages| {
        assert!(messages.iter().all(|m| m.body != "first reply"));
        let root = messages.iter().find(|m| m.body == "a topic")?;
        let thread = root.thread.as_ref()?;
        (thread.replies == 1
            && thread
                .latest
                .as_ref()
                .is_some_and(|(_, line)| line == "first reply"))
        .then(|| root.event_id.clone().unwrap())
    })
    .await;

    anemo.handle.send(ConversationCommand::MarkRead(id.clone()));
    anemo
        .expect(
            "reading the room leaves replies unread",
            |event| match event {
                BackendEvent::Room(RoomEvent::ConversationsReset(list))
                    if list.iter().any(|c| {
                        c.id == id
                            && c.unread == 1
                            && c.thread_unread.get(root_event.as_str()) == Some(&1)
                    }) =>
                {
                    Some(())
                }
                _ => None,
            },
        )
        .await;
    anemo.handle.send(ThreadCommand::OpenThread {
        conversation: id.clone(),
        root: root.clone(),
    });
    anemo
        .handle
        .send(ThreadCommand::LoadOlderInThread(id.clone()));
    let first_reply = expect_thread(&anemo, "the thread", &id, |messages| {
        let bodies: Vec<&str> = messages.iter().map(|m| m.body.as_str()).collect();
        (bodies == ["a topic", "first reply"]).then(|| messages[1].id.clone())
    })
    .await;

    room.send(RoomMessageEventContent::text_plain("unseen in the room"))
        .await
        .unwrap();
    expect_timeline(&anemo, "the new room message", &id, |messages| {
        messages
            .iter()
            .any(|m| m.body == "unseen in the room")
            .then_some(())
    })
    .await;
    anemo.handle.send(ConversationCommand::MarkRead(id.clone()));
    anemo
        .expect("reading the thread leaves the room unread", |e| match e {
            BackendEvent::Room(RoomEvent::ConversationsReset(list))
                if list
                    .iter()
                    .any(|c| c.id == id && c.unread == 1 && c.thread_unread.is_empty()) =>
            {
                Some(())
            }
            _ => None,
        })
        .await;

    // Sending in the thread, and reacting to a message there.
    anemo.handle.send(MessageCommand::SendText {
        conversation: id.clone(),
        body: "my reply".into(),
        reply_to: None,
        mentions: Vec::new(),
        thread: Some(root.clone()),
        preview: None,
    });
    anemo.handle.send(MessageCommand::ToggleReaction {
        conversation: id.clone(),
        message_id: first_reply.clone(),
        key: "👀".into(),
    });
    expect_thread(&anemo, "the reply and reaction", &id, |messages| {
        let mine = messages.iter().find(|m| m.body == "my reply")?;
        let reacted = messages.iter().find(|m| m.id == first_reply)?;
        (mine.state == MessageState::Sent && reacted.reactions.len() == 1).then_some(())
    })
    .await;
    expect_timeline(&anemo, "two replies", &id, |messages| {
        assert!(messages.iter().all(|m| m.body != "my reply"));
        let root = messages.iter().find(|m| m.body == "a topic")?;
        (root.thread.as_ref()?.replies == 2).then_some(())
    })
    .await;

    // The friend gets it as a reply in the thread.
    tokio::time::timeout(STEP, async {
        loop {
            let chunk = room
                .messages(MessagesOptions::backward())
                .await
                .unwrap()
                .chunk;
            let threaded = chunk.iter().any(|event| {
                let Ok(AnySyncTimelineEvent::MessageLike(AnySyncMessageLikeEvent::RoomMessage(
                    SyncMessageLikeEvent::Original(message),
                ))) = event.raw().deserialize()
                else {
                    return false;
                };
                message.content.body() == "my reply"
                    && matches!(
                        &message.content.relates_to,
                        Some(Relation::Thread(thread)) if thread.event_id == root_event
                    )
            });
            if threaded {
                break;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    })
    .await
    .expect("the friend never got the reply in the thread");

    anemo.handle.send(ThreadCommand::CloseThread(id.clone()));
    anemo.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a test homeserver; see the module docs"]
async fn a_search_goes_on_to_the_start_of_a_room() {
    let hs = homeserver();
    let user = unique("further");
    register(&hs, &user).await;
    let first = Anemo::sign_in(&hs, &user);
    first
        .expect_trust(DeviceTrust::Verified, RecoveryStatus::Disabled)
        .await;
    first
        .handle
        .send(EncryptionCommand::EnableRecovery { passphrase: None });
    let key = expect_recovery_key(&first).await;
    first.handle.send(RoomCommand::CreateRoom {
        name: "Kitchen".into(),
        private: true,
        invite: Vec::new(),
        space: None,
    });
    let room = first.ready("the room").await;
    first
        .handle
        .send(ConversationCommand::OpenConversation(room.clone()));
    let say = async |body: String| {
        first.handle.send(MessageCommand::SendText {
            conversation: room.clone(),
            body: body.clone(),
            reply_to: None,
            mentions: Vec::new(),
            thread: None,
            preview: None,
        });
        first
            .expect("a message sent", |e| match e {
                BackendEvent::Timeline(
                    TimelineEvent::TimelineReset { messages, .. }
                    | TimelineEvent::MessagesUpserted { messages, .. },
                ) => messages
                    .iter()
                    .find(|m| m.body == body && m.state == MessageState::Sent)
                    .cloned(),
                _ => None,
            })
            .await
    };
    say("Tomato soup".into()).await;
    let edited = say("plain bread".into()).await;
    // More than one page, and more than one key.
    for n in 0..130 {
        say(format!("filler {n}")).await;
    }
    first.handle.send(MessageCommand::EditMessage {
        conversation: room.clone(),
        message_id: edited.id,
        body: "bread, then more soup".into(),
    });
    first
        .expect("the edit", |e| match e {
            BackendEvent::Timeline(
                TimelineEvent::TimelineReset { messages, .. }
                | TimelineEvent::MessagesUpserted { messages, .. },
            ) => messages.iter().any(|m| m.edited).then_some(()),
            _ => None,
        })
        .await;
    // Its keys go to the backup with one of its next syncs.
    let other = OtherDevice::sign_in(&hs, &user).await;
    tokio::time::timeout(STEP, async {
        use matrix_sdk::ruma::api::client::backup::get_latest_backup_info::v3::Request;
        while other.client.send(Request::new()).await.unwrap().count < 2_u8.into() {
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    })
    .await
    .expect("the keys were not backed up");
    first.stop().await;

    let second = Anemo::sign_in(&hs, &user);
    second
        .expect_trust(DeviceTrust::Unverified, RecoveryStatus::Incomplete)
        .await;
    second.handle.send(EncryptionCommand::Recover(key));
    second
        .expect_trust(DeviceTrust::Verified, RecoveryStatus::Enabled)
        .await;
    // Started again, it believes it has the last months already.
    let (dir, account) = second.stop_keeping_data().await;
    let matrix = dir.path().join("accounts").join(&account.0).join("matrix");
    let now = caelum_core::now_ms().to_string();
    std::fs::write(matrix.join("search-filled"), now).unwrap();
    let second = Anemo::restore(dir, account);
    expect_listed(&second, "the room there", &room, Some(&|_| true)).await;
    second
        .handle
        .send(ConversationCommand::OpenConversation(room.clone()));
    second
        .expect("the newest messages", |e| match e {
            BackendEvent::Timeline(
                TimelineEvent::TimelineReset { messages, .. }
                | TimelineEvent::MessagesUpserted { messages, .. },
            ) => messages
                .iter()
                .any(|m| m.body == "filler 129")
                .then_some(()),
            _ => None,
        })
        .await;
    second.handle.send(ConversationCommand::Search {
        conversation: room.clone(),
        query: "soup".into(),
    });
    let messages = second
        .expect("the first answer", |e| match e {
            BackendEvent::Timeline(TimelineEvent::SearchResults { messages, .. }) => {
                Some(messages.clone())
            }
            _ => None,
        })
        .await;
    assert!(messages.is_empty(), "found without going on: {messages:?}");
    second.handle.send(ConversationCommand::SearchFurther {
        conversation: room.clone(),
        query: "soup".into(),
        known: Vec::new(),
    });
    let mut found = Vec::new();
    let whole = second
        .expect("the end of the search", |e| match e {
            BackendEvent::Timeline(TimelineEvent::SearchedFurther {
                messages,
                whole,
                done,
                error,
                ..
            }) => {
                assert_eq!(*error, None);
                found.extend(messages.iter().map(|m| m.body.clone()));
                done.then_some(*whole)
            }
            _ => None,
        })
        .await;
    found.sort();
    assert_eq!(found, ["Tomato soup", "bread, then more soup"]);
    assert!(whole);
    second.stop().await;
}

/// With the setting on, a room's history loads to its start by itself.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn whole_histories_load_to_be_searched() {
    let hs = homeserver();
    let user = unique("history");
    register(&hs, &user).await;
    let other = OtherDevice::sign_in(&hs, &user).await;
    let mut create = create_room::v3::Request::new();
    create.name = Some("Kitchen".into());
    let room = other.client.create_room(create).await.unwrap();
    let id = ConversationId(room.room_id().to_string());
    let say = async |body: String| {
        room.send(RoomMessageEventContent::text_plain(body))
            .await
            .unwrap();
    };
    say("Tomato soup".into()).await;
    for n in 0..150 {
        say(format!("filler {n}")).await;
    }
    let anemo = Anemo::sign_in(&hs, &user);
    expect_listed(&anemo, "the room", &id, Some(&|_| true)).await;
    // Started again, it believes it has the last months already.
    let (dir, account) = anemo.stop_keeping_data().await;
    let matrix = dir.path().join("accounts").join(&account.0).join("matrix");
    let now = caelum_core::now_ms().to_string();
    std::fs::write(matrix.join("search-filled"), now).unwrap();
    let anemo = Anemo::restore(dir, account);
    expect_listed(&anemo, "the room there", &id, Some(&|_| true)).await;
    let search = async || {
        anemo.handle.send(ConversationCommand::Search {
            conversation: id.clone(),
            query: "soup".into(),
        });
        anemo
            .expect("an answer", |e| match e {
                BackendEvent::Timeline(TimelineEvent::SearchResults { messages, note, .. }) => {
                    Some((messages.len(), note.clone().unwrap()))
                }
                _ => None,
            })
            .await
    };
    // The room is listed a little before the whole list has loaded, which is
    // when it looks at how far back it has messages.
    tokio::time::timeout(STEP, async {
        loop {
            let (found, note) = search().await;
            assert_eq!(found, 0, "{note}");
            if note == "Searched the messages of about the last three months." {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("it does not believe it has the last months");
    anemo.handle.send(AccountCommand::SetLoadsHistory(true));
    anemo
        .expect("the setting", |e| match e {
            BackendEvent::Account(AccountEvent::LoadsHistory(true)) => Some(()),
            _ => None,
        })
        .await;
    tokio::time::timeout(STEP, async {
        while search().await != (1, "Searched all messages of this chat.".into()) {
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    })
    .await
    .expect("the history did not load");
    anemo.stop().await;
}

/// The homeserver as one with message retention policies (MSC1763) would
/// look, which Synapse does not offer: it forwards every request but its
/// retention configuration, which has no policies or limits of its own,
/// so rooms' `m.room.retention` events apply as they are.
async fn with_retention_policies(hs: &str) -> String {
    in_front_of(hs, |_, path| {
        path.contains("/org.matrix.msc1763/retention/configuration")
            .then_some((200, r#"{"policies":{},"limits":{}}"#))
    })
    .await
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn messages_past_the_rooms_lifetime_are_hidden() {
    let hs = homeserver();
    let me = unique("me");
    let friend = unique("friend");
    register(&hs, &me).await;
    register(&hs, &friend).await;
    let other = OtherDevice::sign_in(&hs, &friend).await;
    let my_id = format!("@{me}:{}", other.client.user_id().unwrap().server_name());

    // A room that keeps messages for ten seconds.
    const LIFETIME_MS: u64 = 10_000;
    let mut create = create_room::v3::Request::new();
    create.name = Some("Fleeting".into());
    create.invite = vec![my_id.as_str().try_into().unwrap()];
    let room = other.client.create_room(create).await.unwrap();
    room.send_state_event_raw(
        "m.room.retention",
        "",
        serde_json::json!({ "max_lifetime": LIFETIME_MS }),
    )
    .await
    .unwrap();
    room.send(RoomMessageEventContent::text_plain("old news"))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(LIFETIME_MS + 1_000)).await;
    let room_id = ConversationId(room.room_id().to_string());

    let anemo = Anemo::sign_in(&with_retention_policies(&hs).await, &me);
    anemo.handle.send(RoomCommand::Join {
        target: room_id.0.clone(),
        via: Vec::new(),
        reason: None,
    });
    assert_eq!(anemo.ready("joined").await, room_id);
    anemo
        .handle
        .send(ConversationCommand::OpenConversation(room_id.clone()));
    expect_details(
        &anemo,
        "the room's message lifetime",
        &room_id,
        room_settings(|r| {
            r.message_lifetime
                == Some(caelum_core::MessageLifetime {
                    max_ms: LIFETIME_MS,
                    enforced: true,
                })
        }),
    )
    .await;

    // Once the old message is stored here, opening the room again finds it
    // expired, while a new one stays.
    room.send(RoomMessageEventContent::text_plain("fresh"))
        .await
        .unwrap();
    expect_timeline(&anemo, "the new message", &room_id, |messages| {
        messages.iter().any(|m| m.body == "fresh").then_some(())
    })
    .await;
    anemo
        .handle
        .send(ConversationCommand::CloseConversation(room_id.clone()));
    anemo
        .handle
        .send(ConversationCommand::OpenConversation(room_id.clone()));
    expect_timeline(&anemo, "the old message hidden", &room_id, |messages| {
        (messages.iter().any(|m| m.body == "fresh")
            && !messages.iter().any(|m| m.body == "old news"))
        .then_some(())
    })
    .await;
    anemo.stop().await;
}

/// How a room's message lifetime is set on the server, by the name Synapse
/// goes by or that of the proposal. The SDK only knows the latter.
fn retention_url(hs: &str, room: &str, name: &str) -> String {
    format!("{hs}/_matrix/client/v3/rooms/{room}/state/{name}")
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn a_rooms_message_lifetime_changes() {
    const DAY_MS: u64 = 24 * 3_600_000;
    let hs = homeserver();
    let me = unique("me");
    let friend = unique("friend");
    register(&hs, &me).await;
    register(&hs, &friend).await;
    let other = OtherDevice::sign_in(&hs, &friend).await;
    let my_id = format!("@{me}:{}", other.client.user_id().unwrap().server_name());
    let token = other.client.access_token().unwrap();
    let http = matrix_sdk::reqwest::Client::new();

    // A limit set as Synapse knows it, long before the latest messages.
    let mut create = create_room::v3::Request::new();
    create.name = Some("Fleeting".into());
    create.invite = vec![my_id.as_str().try_into().unwrap()];
    let room = other.client.create_room(create).await.unwrap();
    let id = ConversationId(room.room_id().to_string());
    let stable = retention_url(&hs, &id.0, "m.room.retention");
    let answer = http
        .put(&stable)
        .bearer_auth(&token)
        .body(serde_json::json!({ "max_lifetime": DAY_MS }).to_string())
        .send()
        .await
        .unwrap();
    assert!(answer.status().is_success());
    for n in 0..25 {
        room.send(RoomMessageEventContent::text_plain(format!("message {n}")))
            .await
            .unwrap();
    }
    let anemo = Anemo::sign_in(&with_retention_policies(&hs).await, &me);
    anemo.handle.send(RoomCommand::Join {
        target: id.0.clone(),
        via: Vec::new(),
        reason: None,
    });
    assert_eq!(anemo.ready("joined").await, id);
    anemo
        .handle
        .send(ConversationCommand::OpenConversation(id.clone()));
    let lifetime = |days: u64| caelum_core::MessageLifetime {
        max_ms: days * DAY_MS,
        enforced: true,
    };
    let day = room_settings(|r| {
        // Only those who look after the room change it.
        r.message_lifetime == Some(lifetime(1)) && r.lifetime_limits.is_none()
    });
    expect_details(&anemo, "the limit of a day", &id, day).await;

    // Set here, it is there by both names.
    anemo.handle.send(RoomCommand::CreateRoom {
        name: "Own".into(),
        private: true,
        invite: Vec::new(),
        space: None,
    });
    let own = anemo.ready("a room").await;
    anemo
        .handle
        .send(ConversationCommand::OpenConversation(own.clone()));
    let free = room_settings(|r| {
        r.message_lifetime.is_none() && r.lifetime_limits.is_some_and(|l| l.unlimited && l.enforced)
    });
    expect_details(&anemo, "no limit", &own, free).await;
    let mine = OtherDevice::sign_in(&hs, &me).await;
    let token = mine.client.access_token().unwrap();
    for days in [Some(7), None] {
        let max_ms = days.map(|days| days * DAY_MS);
        anemo.handle.send(RoomCommand::SetMessageLifetime {
            conversation: own.clone(),
            max_ms,
        });
        let set = room_settings(|r| r.message_lifetime == days.map(lifetime));
        expect_details(&anemo, "the new limit", &own, set).await;
        let content = max_ms.map_or(
            serde_json::json!({}),
            |max| serde_json::json!({ "max_lifetime": max }),
        );
        for name in ["m.room.retention", "org.matrix.msc1763.retention"] {
            // The second is sent after the first, which the room may show.
            let mut found = serde_json::Value::Null;
            for _ in 0..20 {
                let answer = http.get(retention_url(&hs, &own.0, name));
                let answer = answer.bearer_auth(&token).send().await.unwrap();
                found = serde_json::from_slice(&answer.bytes().await.unwrap()).unwrap();
                if found == content {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            assert_eq!(found, content, "{name}");
        }
    }
    anemo.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn links_lead_to_rooms_and_to_messages_in_their_threads() {
    let hs = homeserver();
    let me = unique("me");
    let friend = unique("friend");
    register(&hs, &me).await;
    register(&hs, &friend).await;
    let other = OtherDevice::sign_in(&hs, &friend).await;
    let server = other.client.user_id().unwrap().server_name().to_owned();
    let alias = unique("linked");
    let mut create = create_room::v3::Request::new();
    create.preset = Some(create_room::v3::RoomPreset::PublicChat);
    create.room_alias_name = Some(alias.clone());
    let room = other.client.create_room(create).await.unwrap();
    let say = async |body: &str, thread: Option<&matrix_sdk::ruma::OwnedEventId>| {
        let mut content = RoomMessageEventContent::text_plain(body);
        content.relates_to =
            thread.map(|root| Relation::Thread(Thread::plain(root.clone(), root.clone())));
        room.send(content).await.unwrap().response.event_id
    };
    let root = say("a topic", None).await;
    let reply = say("a reply", Some(&root)).await;

    let link = format!("https://matrix.to/#/%23{alias}:{server}/{reply}?via={server}");
    let Some(caelum_core::ChatLink::Room {
        room: target,
        via,
        message,
    }) = (caelum_matrix::BACKEND.chat_link)(&link)
    else {
        panic!("{link} leads to no room");
    };
    assert_eq!(message.as_deref(), Some(reply.as_str()));
    let anemo = Anemo::sign_in(&hs, &me);
    let preview = async |anemo: &Anemo| {
        anemo.handle.send(RoomCommand::PreviewRoom {
            target: target.clone(),
            via: via.clone(),
        });
        anemo
            .expect("the room linked to", |e| match e {
                BackendEvent::Room(RoomEvent::RoomPreview { target: t, result })
                    if *t == target =>
                {
                    Some(result.clone().unwrap())
                }
                _ => None,
            })
            .await
    };
    let before = preview(&anemo).await;
    assert_eq!(before.room.id.0, room.room_id().as_str());
    assert!(!before.room.joined);
    anemo.handle.send(RoomCommand::Join {
        target: target.clone(),
        via: via.clone(),
        reason: None,
    });
    let id = anemo.ready("joined by the link").await;
    assert_eq!(id, before.room.id);
    expect_listed(&anemo, "joined", &id, Some(&|c| c.invite.is_none())).await;
    assert!(preview(&anemo).await.room.joined);

    // A link made here names the room's server, and leads back.
    anemo
        .handle
        .send(ConversationCommand::OpenConversation(id.clone()));
    let details = anemo
        .expect("the room's servers", |e| match e {
            BackendEvent::Room(RoomEvent::Details(details)) if details.conversation == id => {
                Some(details.clone())
            }
            _ => None,
        })
        .await;
    assert_eq!(details.via, [server.to_string()]);
    let made = caelum_core::ChatLink::to_message(&id, reply.as_str(), &details.via);
    let link = (caelum_matrix::BACKEND.link_to)(&made).unwrap();
    assert_eq!((caelum_matrix::BACKEND.chat_link)(&link), Some(made));

    let find = async |message: &str| {
        anemo.handle.send(ConversationCommand::FindMessage {
            conversation: id.clone(),
            message: message.to_owned(),
        });
        anemo
            .expect("where the message is", |e| match e {
                BackendEvent::Timeline(TimelineEvent::MessageFound {
                    message: m, result, ..
                }) if m == message => Some(result.clone()),
                _ => None,
            })
            .await
    };
    let found = find(reply.as_str()).await.unwrap();
    assert_eq!(found.thread.as_deref(), Some(root.as_str()));
    assert!(found.timestamp_ms > 0);
    assert_eq!(find(root.as_str()).await.unwrap().thread, None);
    find("$nothing-of-the-kind").await.unwrap_err();
    anemo.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn changes_to_a_room_show_among_its_messages() {
    use caelum_core::ChangeKind;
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
    expect_listed(&anemo, "invited", &id, Some(&|c| c.invite.is_some())).await;
    anemo.handle.send(ConversationCommand::AnswerInvite {
        conversation: id.clone(),
        accept: true,
    });
    expect_listed(&anemo, "joined", &id, Some(&|c| c.invite.is_none())).await;
    room.set_name("Garden".into()).await.unwrap();
    let hello = room
        .send(RoomMessageEventContent::text_plain("hello"))
        .await
        .unwrap()
        .response
        .event_id;
    // A receipt at the change after it counts for the message.
    room.set_room_topic("Beds and borders").await.unwrap();
    anemo
        .handle
        .send(ConversationCommand::OpenConversation(id.clone()));
    anemo
        .handle
        .send(ConversationCommand::LoadOlder(id.clone()));
    let messages = expect_timeline(&anemo, "the changes and the message", &id, |messages| {
        let has = |body: &str| messages.iter().any(|m| m.body.ends_with(body));
        (has("created this room") && has("“Beds and borders”")).then(|| messages.to_vec())
    })
    .await;
    let changes: Vec<(ChangeKind, &str)> = messages
        .iter()
        .filter_map(|m| Some((m.change.as_ref()?.what, m.body.as_str())))
        .collect();
    let by = |did: &str| format!("{friend} {did}");
    let expected = [
        (ChangeKind::Created, by("created this room")),
        (ChangeKind::Joined, by("joined")),
        (ChangeKind::Invited, by("invited you")),
        (ChangeKind::Joined, "You joined".to_owned()),
        (ChangeKind::Room, by("named the room “Garden”")),
        (
            ChangeKind::Room,
            by("changed the topic to “Beds and borders”"),
        ),
    ];
    let expected: Vec<(ChangeKind, &str)> = expected
        .iter()
        .map(|(what, s)| (*what, s.as_str()))
        .collect();
    assert_eq!(changes, expected);
    let at = messages
        .iter()
        .position(|m| m.event_id.as_deref() == Some(hello.as_str()))
        .unwrap();
    assert_eq!(at, messages.len() - 2, "in the order they came");
    anemo.stop().await;
}
