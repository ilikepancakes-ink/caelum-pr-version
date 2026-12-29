// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Files, pictures, videos and link previews.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use caelum_core::{
    AccountId, AttachmentKind, BackendEvent, ConversationCommand, ConversationId, LoginRequest,
    MediaCommand, MediaEvent, Message, MessageCommand, MessageState, Protocol, RoomCommand,
    RoomEvent, StartMode, ThreadCommand, TimelineEvent,
};
use matrix_sdk::room::MessagesOptions;
use matrix_sdk::ruma::api::client::room::create_room;
use matrix_sdk::ruma::events::relation::Thread;
use matrix_sdk::ruma::events::room::message::{MessageType, Relation, RoomMessageEventContent};
use matrix_sdk::ruma::events::{
    AnySyncMessageLikeEvent, AnySyncTimelineEvent, SyncMessageLikeEvent,
};

use crate::common::{self, STEP, in_front_of, login};
use crate::support::{
    Anemo, OtherDevice, PASSWORD, PNG, expect_listed, expect_timeline, friend_sees, homeserver,
    register, unique,
};

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn send_and_fetch_files() {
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
    let room_id = ConversationId(room.room_id().to_string());
    let anemo = Anemo::sign_in(&hs, &me);
    anemo.handle.send(RoomCommand::Join {
        target: room_id.0.clone(),
        via: Vec::new(),
        reason: None,
    });
    expect_listed(&anemo, "joined", &room_id, Some(&|c| c.invite.is_none())).await;
    anemo
        .handle
        .send(ConversationCommand::OpenConversation(room_id.clone()));

    // A 1×1 PNG and a text file.
    let dir = tempfile::tempdir().unwrap();
    let png = dir.path().join("dot.png");
    std::fs::write(&png, PNG).unwrap();
    let notes = dir.path().join("notes.txt");
    std::fs::write(&notes, "hello file").unwrap();
    for path in [&png, &notes] {
        anemo.handle.send(MessageCommand::SendFile {
            conversation: room_id.clone(),
            path: path.clone(),
            caption: String::new(),
            spoiler: None,
            reply_to: None,
            mentions: Vec::new(),
            thread: None,
        });
    }
    let (image, file) = expect_timeline(&anemo, "both files, sent", &room_id, |messages| {
        let sent = |name: &str| {
            messages.iter().find(|m| {
                m.state == MessageState::Sent
                    && m.attachment.as_ref().is_some_and(|a| a.name == name)
            })
        };
        Some((sent("dot.png")?.clone(), sent("notes.txt")?.clone()))
    })
    .await;
    let attachment = image.attachment.clone().unwrap();
    assert_eq!(attachment.kind, AttachmentKind::Image);
    assert_eq!(attachment.dimensions, Some((1, 1)));
    assert_eq!(file.attachment.as_ref().unwrap().kind, AttachmentKind::File);
    assert_eq!(file.body, "");

    // A caption is formatted like a message, and a file can be a reply.
    let captioned = dir.path().join("captioned.txt");
    std::fs::write(&captioned, "more").unwrap();
    anemo.handle.send(MessageCommand::SendFile {
        conversation: room_id.clone(),
        path: captioned,
        caption: "the *whole* list".into(),
        spoiler: None,
        reply_to: Some(file.id.clone()),
        mentions: Vec::new(),
        thread: None,
    });
    let captioned = expect_timeline(&anemo, "the file with a caption", &room_id, |messages| {
        messages
            .iter()
            .find(|m| {
                m.state == MessageState::Sent
                    && m.attachment
                        .as_ref()
                        .is_some_and(|a| a.name == "captioned.txt")
            })
            .cloned()
    })
    .await;
    assert_eq!(captioned.body, "the *whole* list");
    assert!(captioned.formatted.is_some() && captioned.reply_to.is_some());

    // A poll from here can be voted in.
    anemo.handle.send(MessageCommand::CreatePoll {
        conversation: room_id.clone(),
        poll: caelum_core::NewPoll {
            question: "Lunch?".into(),
            answers: vec!["Soup".into(), "Rice".into()],
            max_selections: 1,
            disclosed: true,
        },
        thread: None,
    });
    let asked = expect_timeline(&anemo, "the poll", &room_id, |messages| {
        messages
            .iter()
            .find(|m| m.state == MessageState::Sent && m.poll.is_some())
            .cloned()
    })
    .await;
    assert_eq!(asked.poll.as_ref().unwrap().question, "Lunch?");
    // Until someone votes, it can be changed.
    let change = |question: &str| MessageCommand::EditPoll {
        conversation: room_id.clone(),
        message_id: asked.id.clone(),
        poll: caelum_core::NewPoll {
            question: question.into(),
            answers: vec!["Bread".into(), "Rice".into()],
            max_selections: 1,
            disclosed: true,
        },
    };
    anemo.handle.send(change("Dinner?"));
    let poll = expect_timeline(&anemo, "the changed poll", &room_id, |messages| {
        let message = messages.iter().find(|m| m.id == asked.id)?;
        let poll = message.poll.clone()?;
        (poll.question == "Dinner?" && message.state == MessageState::Sent).then_some(poll)
    })
    .await;
    assert!(poll.disclosed && poll.max_selections == 1);
    assert_eq!(poll.answers[0].text, "Bread");
    anemo.handle.send(MessageCommand::VotePoll {
        conversation: room_id.clone(),
        message_id: asked.id.clone(),
        answers: vec![poll.answers[1].id.clone()],
    });
    expect_timeline(&anemo, "the vote", &room_id, |messages| {
        let poll = messages.iter().find(|m| m.id == asked.id)?.poll.as_ref()?;
        (poll.answers[1].text == "Rice" && poll.answers[1].votes == 1).then_some(())
    })
    .await;

    for (message, thumbnail) in [(&image, true), (&file, false)] {
        anemo.handle.send(MediaCommand::FetchMedia {
            conversation: room_id.clone(),
            message_id: message.id.clone(),
            thumbnail,
        });
    }
    let mut results = HashMap::new();
    anemo
        .expect("both downloads", |e| {
            if let BackendEvent::Media(MediaEvent::Media {
                message_id, result, ..
            }) = e
            {
                results.insert(message_id.clone(), result.clone());
            }
            (results.len() == 2).then_some(())
        })
        .await;
    // The picture was sent from here, so the whole of it is on this device
    // and serves as its thumbnail.
    let thumbnail = results[&image.id].clone().expect("thumbnail");
    assert_eq!(thumbnail.as_slice(), PNG);
    let text = results[&file.id].clone().expect("file");
    assert_eq!(text.as_slice(), b"hello file");

    let saved = dir.path().join("saved.txt");
    anemo.handle.send(MediaCommand::SaveMedia {
        conversation: room_id.clone(),
        message_id: file.id.clone(),
        path: saved.clone(),
        early: false,
    });
    tokio::time::timeout(STEP, async {
        while std::fs::read(&saved).ok().as_deref() != Some(b"hello file".as_slice()) {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("the file was never saved");

    // Saving a file from the server tells how far it has come.
    let data: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
    room.send_attachment(
        "data.bin",
        &"application/octet-stream".parse().unwrap(),
        data.clone(),
        matrix_sdk::attachment::AttachmentConfig::new(),
    )
    .await
    .unwrap();
    let received = expect_timeline(&anemo, "the friend's file", &room_id, |messages| {
        messages
            .iter()
            .find(|m| m.attachment.as_ref().is_some_and(|a| a.name == "data.bin"))
            .cloned()
    })
    .await;
    let saved = dir.path().join("data.bin");
    anemo.handle.send(MediaCommand::SaveMedia {
        conversation: room_id.clone(),
        message_id: received.id.clone(),
        path: saved.clone(),
        early: true,
    });
    // It is not encrypted, so its start can be used at once.
    let arriving = anemo
        .expect("the start of the file", |e| match e {
            BackendEvent::Media(MediaEvent::Arriving { path, file }) if *path == saved => {
                Some(file.clone())
            }
            _ => None,
        })
        .await;
    anemo
        .expect("download progress", |e| match e {
            BackendEvent::Media(MediaEvent::DownloadProgress {
                message_id,
                received: bytes,
                total,
                ..
            }) if *message_id == received.id => {
                assert!(*bytes <= data.len() as u64);
                assert!(total.is_none_or(|t| t == data.len() as u64), "{total:?}");
                Some(())
            }
            _ => None,
        })
        .await;
    anemo
        .expect("the friend's file saved", |e| match e {
            BackendEvent::Media(MediaEvent::Saved(path)) if *path == saved => Some(()),
            _ => None,
        })
        .await;
    assert_eq!(std::fs::read(&saved).unwrap(), data);
    assert_eq!(arriving.size(), Some(data.len() as u64));

    // A large picture goes with a thumbnail of the same shape, which other
    // clients show without downloading the whole.
    let big = dir.path().join("field.png");
    image::RgbImage::from_pixel(1200, 900, image::Rgb([30, 140, 60]))
        .save(&big)
        .unwrap();
    anemo.handle.send(MessageCommand::SendFile {
        conversation: room_id.clone(),
        path: big,
        caption: String::new(),
        spoiler: None,
        reply_to: None,
        mentions: Vec::new(),
        thread: None,
    });
    let thumbnail = tokio::time::timeout(STEP, async {
        loop {
            let chunk = room
                .messages(MessagesOptions::backward())
                .await
                .unwrap()
                .chunk;
            let info = chunk.iter().find_map(|event| {
                let AnySyncTimelineEvent::MessageLike(AnySyncMessageLikeEvent::RoomMessage(
                    SyncMessageLikeEvent::Original(message),
                )) = event.raw().deserialize().ok()?
                else {
                    return None;
                };
                let MessageType::Image(image) = message.content.msgtype else {
                    return None;
                };
                (image.body == "field.png").then_some(image.info?)
            });
            if let Some(info) = info {
                break info;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    })
    .await
    .expect("the friend never received the picture");
    assert!(thumbnail.thumbnail_source.is_some(), "{thumbnail:?}");
    assert_eq!(thumbnail.is_animated, Some(false));
    let blurhash = thumbnail.blurhash.expect("a BlurHash");
    assert_eq!(blurhash.len(), 28, "{blurhash}");
    let thumbnail = thumbnail.thumbnail_info.expect("thumbnail info");
    assert_eq!(
        (thumbnail.width, thumbnail.height),
        (Some(800u32.into()), Some(600u32.into()))
    );
    assert_eq!(thumbnail.mimetype.as_deref(), Some("image/jpeg"));
}

/// The name of a file its sender hides may give away what it shows, so
/// nothing that cannot hide it says it.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn hidden_files_are_not_named() {
    const LINE: &str = "File: [spoiler]";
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

    let sent = room
        .send_raw(
            "m.room.message",
            serde_json::json!({
                "msgtype": "m.file",
                "body": "she wins.txt",
                "url": "mxc://example.org/end",
                "page.codeberg.everypizza.msc4193.spoiler": true,
            }),
        )
        .await
        .unwrap()
        .response
        .event_id;
    // In the list of chats and in a notification.
    let (mut listed, mut notified) = (None, None);
    let (listed, notified) = anemo
        .expect("the hidden file", |event| {
            match event {
                BackendEvent::Notify(n) if n.conversation == id && n.sender.is_some() => {
                    notified = Some(n.text.clone());
                }
                BackendEvent::Room(RoomEvent::ConversationsReset(list)) => {
                    let here = list.iter().find(|c| c.id == id);
                    let line = here.and_then(|c| c.last_message.clone());
                    listed = line.filter(|line| line.contains("File"));
                }
                _ => {}
            }
            listed.clone().zip(notified.clone())
        })
        .await;
    assert_eq!(listed, format!("{friend}: {LINE}"));
    assert_eq!(notified, LINE);

    // Where another message quotes it.
    anemo
        .handle
        .send(ConversationCommand::OpenConversation(id.clone()));
    let mut reply = RoomMessageEventContent::text_plain("I knew it");
    reply.relates_to = Some(Relation::Reply(
        matrix_sdk::ruma::events::relation::Reply::with_event_id(sent.clone()),
    ));
    room.send(reply).await.unwrap();
    let quote = expect_timeline(&anemo, "the quoted file", &id, |messages| {
        let reply = messages.iter().find(|m| m.body == "I knew it")?;
        let quote = reply.reply_to.clone()?.body;
        (quote != "Loading…").then_some(quote)
    })
    .await;
    assert_eq!(quote, LINE);

    // Among the threads.
    let mut in_thread = RoomMessageEventContent::text_plain("did she?");
    let thread = Thread::plain(sent.clone(), sent.clone());
    in_thread.relates_to = Some(Relation::Thread(thread));
    room.send(in_thread).await.unwrap();
    expect_timeline(&anemo, "the thread", &id, |messages| {
        messages.iter().find_map(|m| m.thread.clone())
    })
    .await;
    anemo.handle.send(ThreadCommand::ListThreads {
        conversation: id.clone(),
        more: false,
    });
    let root = anemo
        .expect("the list of threads", |e| match e {
            BackendEvent::Timeline(TimelineEvent::ThreadList { entries, .. }) => {
                Some(entries[0].body.clone())
            }
            _ => None,
        })
        .await;
    assert_eq!(root, LINE);

    // A search finds it by its name, and does not say that.
    anemo.handle.send(ConversationCommand::Search {
        conversation: id.clone(),
        query: "wins".into(),
    });
    let found = anemo
        .expect("the search", |e| match e {
            BackendEvent::Timeline(TimelineEvent::SearchResults { messages, .. }) => {
                Some(messages.clone())
            }
            _ => None,
        })
        .await;
    let found: Vec<&str> = found.iter().map(|m| m.body.as_str()).collect();
    assert_eq!(found, [LINE]);

    // One's own, from the moment it is sent.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("he loses.txt");
    std::fs::write(&path, "sorry").unwrap();
    anemo.handle.send(MessageCommand::SendFile {
        conversation: id.clone(),
        path,
        caption: String::new(),
        spoiler: Some("the end".into()),
        reply_to: None,
        mentions: Vec::new(),
        thread: None,
    });
    let (mut line, mut arrived) = (false, false);
    anemo
        .expect("the user's own hidden file", |event| {
            match event {
                BackendEvent::Room(RoomEvent::ConversationsReset(list)) => {
                    let here = list.iter().find(|c| c.id == id).unwrap();
                    let last = here.last_message.clone().unwrap_or_default();
                    assert!(!last.contains("loses"), "{last}");
                    line |= last.ends_with(LINE);
                }
                BackendEvent::Timeline(TimelineEvent::TimelineReset { messages, .. }) => {
                    arrived |= messages.iter().any(|m| {
                        let named = m
                            .attachment
                            .as_ref()
                            .is_some_and(|a| a.name.contains("loses"));
                        named && m.state == MessageState::Sent
                    });
                }
                _ => {}
            }
            (line && arrived).then_some(())
        })
        .await;
    anemo.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn several_files_in_one_message() {
    let hs = homeserver();
    let me = unique("me");
    register(&hs, &me).await;
    let anemo = Anemo::sign_in(&hs, &me);
    anemo.handle.send(RoomCommand::CreateRoom {
        name: "Garden".into(),
        private: true,
        invite: vec![],
        space: None,
    });
    let room = anemo
        .expect("a new room", |e| match e {
            BackendEvent::Room(RoomEvent::ConversationReady(id)) => Some(id.clone()),
            _ => None,
        })
        .await;
    anemo
        .handle
        .send(ConversationCommand::OpenConversation(room.clone()));
    let dir = tempfile::tempdir().unwrap();
    let paths = ["rose.png", "bee.png", "plan.txt"].map(|name| dir.path().join(name));
    for (path, side) in paths.iter().take(2).zip([900, 20]) {
        image::RgbImage::from_pixel(side, side, image::Rgb([30, 140, 60]))
            .save(path)
            .unwrap();
    }
    std::fs::write(&paths[2], "hello file").unwrap();
    anemo.handle.send(MessageCommand::SendFiles {
        conversation: room.clone(),
        paths: paths.to_vec(),
        caption: "the *garden*".into(),
        spoiler: Some("the end".into()),
        reply_to: None,
        mentions: Vec::new(),
        thread: None,
    });
    let sent = expect_timeline(&anemo, "the files sent", &room, |messages| {
        let message = messages.iter().find(|m| m.body == "the *garden*")?;
        (message.state == MessageState::Sent).then(|| message.clone())
    })
    .await;
    let check = |message: &Message| {
        assert!(message.formatted.is_some() && message.encrypted);
        let further: Vec<Message> = message.further_files().collect();
        let files: Vec<_> = std::iter::once(message)
            .chain(&further)
            .map(|m| m.attachment.as_ref().unwrap())
            .collect();
        let names: Vec<&str> = files.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["rose.png", "bee.png", "plan.txt"]);
        assert!(
            files
                .iter()
                .all(|a| a.spoiler.as_deref() == Some("the end"))
        );
        assert_eq!(files[0].dimensions, Some((900, 900)));
        assert!(files[0].blurhash.is_some() && files[1].blurhash.is_some());
        further
    };
    let further = check(&sent);

    // Each is there to load, and to forward on its own.
    let load = async |message_id: &str, thumbnail: bool| {
        anemo.handle.send(MediaCommand::FetchMedia {
            conversation: room.clone(),
            message_id: message_id.to_owned(),
            thumbnail,
        });
        anemo
            .expect("a file", |e| match e {
                BackendEvent::Media(MediaEvent::Media {
                    message_id: loaded,
                    result,
                    ..
                }) if loaded == message_id => Some(result.clone()),
                _ => None,
            })
            .await
            .expect("download")
    };
    let picture = std::fs::read(&paths[1]).unwrap();
    assert_eq!(*load(&further[0].id, true).await, picture);
    assert_eq!(*load(&further[1].id, false).await, b"hello file");
    let whole = std::fs::read(&paths[0]).unwrap();
    assert_ne!(*load(&sent.id, true).await, whole);
    assert_eq!(*load(&sent.id, false).await, whole);

    for id in [&sent.id, &further[1].id] {
        anemo.handle.send(MessageCommand::Forward {
            conversation: room.clone(),
            message_id: id.clone(),
            to: room.clone(),
        });
    }
    let (copy, single) = expect_timeline(&anemo, "both forwarded", &room, |messages| {
        let mut copies = messages.iter().filter(|m| m.id != sent.id);
        let copy = copies.clone().find(|m| m.more_files.len() == 2)?;
        let single = copies.find(|m| m.attachment.is_some() && m.more_files.is_empty())?;
        (copy.state == MessageState::Sent && single.state == MessageState::Sent)
            .then(|| (copy.clone(), single.clone()))
    })
    .await;
    check(&copy);
    let single = single.attachment.unwrap();
    assert_eq!(single.name, "plan.txt");
    assert_eq!(single.spoiler.as_deref(), Some("the end"));
    anemo.stop().await;
}

/// A video goes with its first picture, its size and its length, also in a
/// message with other files and ahead of a large file; or without, where the
/// device cannot play it.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn videos_show_before_they_play() {
    let hs = homeserver();
    let (me, friend) = (unique("me"), unique("friend"));
    register(&hs, &me).await;
    register(&hs, &friend).await;
    let other = OtherDevice::sign_in(&hs, &friend).await;
    let my_id = format!("@{me}:{}", other.client.user_id().unwrap().server_name());
    let mut create = create_room::v3::Request::new();
    create.invite = vec![my_id.as_str().try_into().unwrap()];
    let room = other.client.create_room(create).await.unwrap();
    room.enable_encryption().await.unwrap();
    let id = ConversationId(room.room_id().to_string());

    // A device that plays all but one of them.
    let reader: caelum_core::StillReader = Arc::new(|path, max| {
        let (found, still) = async_channel::bounded(1);
        if !path.ends_with("odd.mp4") {
            let _ = found.try_send(caelum_core::Still {
                size: (1920, 1080),
                duration_ms: Some(61_500),
                picture_size: (max, max / 2),
                bgra: [200, 10, 10, 255].repeat((max * max / 2) as usize),
            });
        }
        still
    });
    let dir = tempfile::tempdir().unwrap();
    let mode = StartMode::Login(LoginRequest {
        password: PASSWORD.into(),
        ..login(&hs, &me)
    });
    let account = AccountId::generate(Protocol::Matrix);
    let backend = common::Anemo::start_with(dir.path(), account, mode, |ctx| {
        ctx.read_still = Some(reader);
    });
    let anemo = Anemo { backend, dir };
    anemo.handle.send(RoomCommand::Join {
        target: id.0.clone(),
        via: Vec::new(),
        reason: None,
    });
    anemo.ready("joined the room").await;
    anemo
        .handle
        .send(ConversationCommand::OpenConversation(id.clone()));

    let files = tempfile::tempdir().unwrap();
    let file = |name: &str, size: usize| {
        let path = files.path().join(name);
        std::fs::write(&path, vec![7; size]).unwrap();
        path
    };
    let paths = [
        file("small.mp4", 1000),
        file("large.mp4", 1_500_000),
        file("odd.mp4", 1000),
    ];
    for path in &paths {
        anemo.handle.send(MessageCommand::SendFile {
            conversation: id.clone(),
            path: path.clone(),
            caption: String::new(),
            spoiler: None,
            reply_to: None,
            mentions: Vec::new(),
            thread: None,
        });
    }
    anemo.handle.send(MessageCommand::SendFiles {
        conversation: id.clone(),
        paths: paths.to_vec(),
        caption: String::new(),
        spoiler: None,
        reply_to: None,
        mentions: Vec::new(),
        thread: None,
    });
    let sent = expect_timeline(&anemo, "the videos sent", &id, |messages| {
        let sent = |m: &&Message| m.attachment.is_some() && m.state == MessageState::Sent;
        let sent: Vec<Message> = messages.iter().filter(sent).cloned().collect();
        (sent.len() == 4).then_some(sent)
    })
    .await;
    let mut seen = Vec::new();
    for message in &sent {
        for message in std::iter::once(message.clone()).chain(message.further_files()) {
            let file = message.attachment.as_ref().unwrap();
            assert_eq!(file.kind, AttachmentKind::Video);
            let odd = file.name == "odd.mp4";
            assert_eq!(file.dimensions, (!odd).then_some((1920, 1080)));
            assert_eq!(file.duration_ms, (!odd).then_some(61_500));
            assert_eq!(file.blurhash.is_some(), !odd);
            seen.push(file.name.clone());
            if odd {
                continue;
            }
            let message_id = message.id.clone();
            anemo.handle.send(MediaCommand::FetchMedia {
                conversation: id.clone(),
                message_id: message_id.clone(),
                thumbnail: true,
            });
            let picture = anemo
                .expect("the picture of a video", |e| match e {
                    BackendEvent::Media(MediaEvent::Media {
                        message_id: from,
                        result,
                        ..
                    }) if *from == message_id => Some(result.clone().unwrap()),
                    _ => None,
                })
                .await;
            let picture = image::load_from_memory(&picture).unwrap().into_rgb8();
            assert_eq!(picture.dimensions(), (800, 400));
            assert!(picture.get_pixel(9, 9).0[2] > 190, "it is blue");
        }
    }
    seen.sort();
    let twice = ["large.mp4", "large.mp4", "odd.mp4", "odd.mp4"];
    assert_eq!(seen[..4], twice);
    assert_eq!(seen.len(), 6);

    // Others read the same.
    let friend_gets = tokio::time::timeout(STEP, async {
        loop {
            let options = MessagesOptions::backward();
            let chunk = room.messages(options).await.unwrap().chunk;
            let infos: Vec<serde_json::Value> = chunk
                .iter()
                .filter_map(|event| {
                    let event: serde_json::Value =
                        serde_json::from_str(event.raw().json().get()).ok()?;
                    let named = event["content"]["body"] == "large.mp4";
                    named.then(|| event["content"]["info"].clone())
                })
                .collect();
            if let [info] = &infos[..] {
                break info.clone();
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    });
    let info = friend_gets.await.expect("the friend got it");
    let read = |key: &str| info[key].as_u64().unwrap_or_default();
    assert_eq!((read("w"), read("h")), (1920, 1080));
    assert_eq!((read("duration"), read("size")), (61_500, 1_500_000));
    assert!(info["xyz.amorgan.blurhash"].is_string(), "{info}");
    assert!(info["thumbnail_file"]["url"].is_string(), "{info}");
    assert_eq!(info["thumbnail_info"]["w"], 800);
    anemo.stop().await;
}

/// Serves a page at `/page` that says what it is about, with a picture. The
/// page at `/after-N` is the same and takes N seconds to answer.
async fn page_server() -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let page = format!(
        "<html><head><meta property=\"og:title\" content=\"Growing beans\">\
         <meta property=\"og:description\" content=\"From seed to pod\">\
         <meta property=\"og:image\" content=\"{base}/bean.png\"></head><body>Beans</body></html>"
    );
    let mut picture = Vec::new();
    image::RgbImage::from_pixel(60, 40, image::Rgb([30, 140, 60]))
        .write_to(
            &mut std::io::Cursor::new(&mut picture),
            image::ImageFormat::Png,
        )
        .unwrap();
    let served = Arc::new((page.into_bytes(), picture));
    tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            tokio::spawn(serve_page(stream, served.clone()));
        }
    });
    base
}

async fn serve_page(stream: tokio::net::TcpStream, served: Arc<(Vec<u8>, Vec<u8>)>) {
    use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _};
    let mut stream = tokio::io::BufReader::new(stream);
    let mut asked = String::new();
    loop {
        let mut line = String::new();
        let read = stream.read_line(&mut line).await.unwrap_or(0);
        if read == 0 || line.trim_end().is_empty() {
            break;
        }
        if asked.is_empty() {
            asked = line;
        }
    }
    if let Some((_, rest)) = asked.split_once("/after-") {
        let seconds = rest.split_whitespace().next().unwrap().parse().unwrap();
        tokio::time::sleep(Duration::from_secs(seconds)).await;
    }
    let (kind, body) = match asked.contains("/bean.png") {
        true => ("image/png", &served.1),
        false => ("text/html; charset=utf-8", &served.0),
    };
    let head = format!(
        "HTTP/1.1 200 OK\r\ncontent-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
        body.len()
    );
    let answer = [head.as_bytes(), body].concat();
    let _ = stream.get_mut().write_all(&answer).await;
}

/// What a link shows goes along with an encrypted message, so that its
/// readers need not tell their servers of the link.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn encrypted_messages_bring_link_previews() {
    use caelum_core::{LinkPreview, LinkPreviewResult, PreviewSource, PreviewedLink};
    let hs = homeserver();
    let (me, friend) = (unique("me"), unique("friend"));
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
    anemo.ready("joined the room").await;
    anemo
        .handle
        .send(ConversationCommand::OpenConversation(id.clone()));
    let link = format!("{}/page", page_server().await);

    let fetch = async |source: PreviewSource, asked: bool| -> LinkPreviewResult {
        anemo.handle.send(MediaCommand::FetchLinkPreview {
            conversation: id.clone(),
            url: link.clone(),
            source: source.clone(),
            asked,
        });
        anemo
            .expect("what the link shows", |e| match e {
                BackendEvent::Media(MediaEvent::LinkPreview {
                    source: from,
                    result,
                    ..
                }) if *from == source => Some(result.clone()),
                _ => None,
            })
            .await
    };
    let shown = |body: &str| {
        let (anemo, id, body) = (&anemo, &id, body.to_owned());
        async move {
            expect_timeline(anemo, "the message", id, |messages| {
                let found = messages.iter().find(|m| m.body == body)?;
                (found.state != MessageState::Sending).then(|| found.clone())
            })
            .await
        }
    };
    let say = async |body: &str, previews: serde_json::Value| {
        let content = serde_json::json!({
            "msgtype": "m.text", "body": body, "com.beeper.linkpreviews": previews,
        });
        room.send_raw("m.room.message", content).await.unwrap();
    };
    let brought = serde_json::json!([{ "matched_url": link, "og:title": "Free beans" }]);

    // Where all may read along, the server is asked what the page says.
    let open = format!("before {link}");
    say(&open, brought.clone()).await;
    let this = |sent| PreviewedLink::This {
        url: link.clone(),
        sent,
    };
    assert_eq!(shown(&open).await.previewed, this(false));
    let page = fetch(PreviewSource::Page, false).await;
    assert!(
        matches!(&page, LinkPreviewResult::Ready(page) if page.title.as_deref() == Some("Growing beans")),
        "{page:?}"
    );

    room.enable_encryption().await.unwrap();
    expect_listed(&anemo, "encryption", &id, Some(&|c| c.encrypted)).await;
    assert_eq!(
        fetch(PreviewSource::Page, false).await,
        LinkPreviewResult::AskFirst
    );
    let theirs = format!("theirs {link}");
    say(&theirs, brought).await;
    let theirs = shown(&theirs).await;
    assert_eq!(theirs.previewed, this(true));
    let told = fetch(PreviewSource::Message(theirs.id), false).await;
    assert!(
        matches!(&told, LinkPreviewResult::Ready(page) if page.title.as_deref() == Some("Free beans")),
        "{told:?}"
    );
    let none = format!("none {link}");
    say(&none, serde_json::json!([])).await;
    assert_eq!(shown(&none).await.previewed, PreviewedLink::None);

    // The user sends one along, with its picture.
    let LinkPreviewResult::Ready(LinkPreview { image, .. }) =
        fetch(PreviewSource::Draft, true).await
    else {
        panic!("no preview to send");
    };
    assert!(image.is_some());
    let mine = format!("mine {link}");
    anemo.handle.send(MessageCommand::SendText {
        conversation: id.clone(),
        body: mine.clone(),
        reply_to: None,
        mentions: Vec::new(),
        thread: None,
        preview: Some(link.clone()),
    });
    let friend_gets = async |what: &str, at: &str| -> serde_json::Value {
        tokio::time::timeout(STEP, async {
            loop {
                let options = MessagesOptions::backward();
                let chunk = room.messages(options).await.unwrap().chunk;
                let found = chunk.iter().find_map(|event| {
                    let event: serde_json::Value =
                        serde_json::from_str(event.raw().json().get()).ok()?;
                    let content = event.pointer(at)?;
                    let named = content["body"].as_str()? == what;
                    named.then(|| content["com.beeper.linkpreviews"].clone())
                });
                if let Some(found) = found {
                    return found;
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        })
        .await
        .expect("the friend never got it")
    };
    let sent = friend_gets(&mine, "/content").await;
    assert_eq!(sent[0]["matched_url"], link.as_str());
    assert_eq!(sent[0]["og:title"], "Growing beans");
    assert_eq!(sent[0]["og:image:width"], 60);
    assert!(sent[0].get("og:image").is_none(), "{sent}");
    let own = expect_timeline(&anemo, "the user's own", &id, |messages| {
        let found = messages.iter().find(|m| m.body == mine)?;
        (found.previewed != PreviewedLink::None).then(|| found.clone())
    })
    .await;
    assert_eq!(own.previewed, this(true));
    let LinkPreviewResult::Ready(page) = fetch(PreviewSource::Message(own.id.clone()), false).await
    else {
        panic!("it brought nothing");
    };
    let picture = image::load_from_memory(&page.image.expect("its picture")).unwrap();
    assert_eq!((picture.width(), picture.height()), (60, 40));

    // It stays with a new text that has the link.
    let edited = format!("again {link}");
    anemo.handle.send(MessageCommand::EditMessage {
        conversation: id.clone(),
        message_id: own.id,
        body: edited.clone(),
    });
    let kept = friend_gets(&edited, "/content/m.new_content").await;
    assert_eq!(kept, sent);
    anemo.stop().await;
}

/// A message sent before its preview is there shows at once and waits for it,
/// though not for long, and those sent after it wait behind it.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn a_message_waits_for_its_link_preview() {
    use caelum_core::PreviewSource;
    let hs = homeserver();
    let (me, friend) = (unique("me"), unique("friend"));
    register(&hs, &me).await;
    register(&hs, &friend).await;
    let other = OtherDevice::sign_in(&hs, &friend).await;
    let my_id = format!("@{me}:{}", other.client.user_id().unwrap().server_name());
    let mut create = create_room::v3::Request::new();
    create.invite = vec![my_id.as_str().try_into().unwrap()];
    let room = other.client.create_room(create).await.unwrap();
    room.enable_encryption().await.unwrap();
    let id = ConversationId(room.room_id().to_string());
    let anemo = Anemo::sign_in(&hs, &me);
    anemo.handle.send(RoomCommand::Join {
        target: id.0.clone(),
        via: Vec::new(),
        reason: None,
    });
    anemo.ready("joined the room").await;
    expect_listed(&anemo, "encryption", &id, Some(&|c| c.encrypted)).await;
    anemo
        .handle
        .send(ConversationCommand::OpenConversation(id.clone()));
    let pages = page_server().await;

    let say = |body: &str, preview: Option<String>| {
        anemo.handle.send(MessageCommand::SendText {
            conversation: id.clone(),
            body: body.to_owned(),
            reply_to: None,
            mentions: Vec::new(),
            thread: None,
            preview,
        });
    };
    // Says the link's text and another at once, and gives what the friend
    // gets of them, oldest first, and how long that took.
    let sent = async |link: String| {
        anemo.handle.send(MediaCommand::FetchLinkPreview {
            conversation: id.clone(),
            url: link.clone(),
            source: PreviewSource::Draft,
            asked: true,
        });
        let (with, after) = (format!("see {link}"), format!("after {link}"));
        let start = std::time::Instant::now();
        say(&with, Some(link.clone()));
        say(&after, None);
        expect_timeline(&anemo, "both on their way", &id, |messages| {
            let waits = |body: &str| {
                let mut found = messages.iter().filter(|m| m.body == body);
                found.any(|m| m.state == MessageState::Sending)
            };
            (waits(&with) && waits(&after)).then_some(())
        })
        .await;
        assert!(start.elapsed() < Duration::from_secs(1), "they show late");
        let got: Vec<serde_json::Value> = tokio::time::timeout(STEP, async {
            loop {
                let options = MessagesOptions::backward();
                let chunk = room.messages(options).await.unwrap().chunk;
                let contents = chunk.iter().rev().filter_map(|event| {
                    let event: serde_json::Value =
                        serde_json::from_str(event.raw().json().get()).ok()?;
                    let ours = event["content"]["body"].as_str()?.ends_with(&link);
                    ours.then(|| event["content"].clone())
                });
                let contents: Vec<_> = contents.collect();
                if contents.len() == 2 {
                    break contents;
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        })
        .await
        .expect("the friend got both");
        assert_eq!(got[0]["body"], with);
        assert_eq!(got[1]["body"], after);
        let previews = got[0]["com.beeper.linkpreviews"].clone();
        (previews, start.elapsed())
    };

    let (previews, _) = sent(format!("{pages}/after-2")).await;
    assert_eq!(previews[0]["og:title"], "Growing beans", "{previews}");
    let (previews, took) = sent(format!("{pages}/after-25")).await;
    assert!(previews.is_null(), "{previews}");
    assert!(took < Duration::from_secs(15), "{took:?}");
    anemo.stop().await;
}

/// A large file's message goes out before the file, which uploads after,
/// however long that takes and even if Anemo restarts.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn large_files_follow_their_messages() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU16, Ordering};

    let hs = homeserver();
    let me = unique("me");
    let friend = unique("friend");
    register(&hs, &me).await;
    register(&hs, &friend).await;
    let other = OtherDevice::sign_in(&hs, &friend).await;
    let my_id = format!("@{me}:{}", other.client.user_id().unwrap().server_name());
    // What uploads to a promised place are answered; 0 lets them through.
    let status = Arc::new(AtomicU16::new(503));
    let answered = status.clone();
    let slow = in_front_of(&hs, move |method, path| {
        let held = method == "PUT" && path.starts_with("/_matrix/media/v3/upload/");
        let status = answered.load(Ordering::Relaxed);
        let answer = r#"{"errcode":"M_FORBIDDEN","error":"not now"}"#;
        (held && status != 0).then_some((status, answer))
    })
    .await;
    let mut anemo = Anemo::sign_in(&slow, &me);
    let mut rooms = Vec::new();
    for name in ["Open", "Sealed"] {
        let mut create = create_room::v3::Request::new();
        create.name = Some(name.into());
        create.invite = vec![my_id.as_str().try_into().unwrap()];
        let room = other.client.create_room(create).await.unwrap();
        if name == "Sealed" {
            room.enable_encryption().await.unwrap();
        }
        let id = ConversationId(room.room_id().to_string());
        anemo.handle.send(RoomCommand::Join {
            target: id.0.clone(),
            via: Vec::new(),
            reason: None,
        });
        assert_eq!(anemo.ready("joined").await, id);
        rooms.push((room, id));
    }

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("large.bin");
    let data: Vec<u8> = (0..1_500_000u32).map(|i| (i % 251) as u8).collect();
    std::fs::write(&path, &data).unwrap();
    let send = |anemo: &Anemo, id: &ConversationId| {
        anemo.handle.send(MessageCommand::SendFile {
            conversation: id.clone(),
            path: path.clone(),
            caption: "all of it".into(),
            spoiler: Some(String::new()),
            reply_to: None,
            mentions: Vec::new(),
            thread: None,
        });
    };
    let file = |message: AnySyncMessageLikeEvent| {
        let AnySyncMessageLikeEvent::RoomMessage(SyncMessageLikeEvent::Original(message)) = message
        else {
            return None;
        };
        match message.content.msgtype {
            MessageType::File(file) => Some(file),
            _ => None,
        }
    };
    let mut files = Vec::new();
    for (room, id) in &rooms {
        anemo
            .handle
            .send(ConversationCommand::OpenConversation(id.clone()));
        send(&anemo, id);
        // The friend has the message, and what came after it.
        let found = friend_sees(room, "the file's message", file).await;
        assert_eq!(
            (found.filename.as_deref(), found.body.as_str()),
            (Some("large.bin"), "all of it")
        );
        assert_eq!(
            found.info.as_ref().unwrap().size,
            Some((data.len() as u32).into())
        );
        files.push(found);
        anemo.handle.send(MessageCommand::SendText {
            conversation: id.clone(),
            body: "have a look".into(),
            reply_to: None,
            mentions: Vec::new(),
            thread: None,
            preview: None,
        });
        expect_timeline(&anemo, "the text sent, the file not", id, |messages| {
            let state = |body: &str| Some(messages.iter().find(|m| m.body == body)?.state);
            (state("have a look")? == MessageState::Sent
                && state("all of it")? == MessageState::Sending)
                .then_some(())
        })
        .await;
    }

    // It goes on after a restart, once the server takes the files.
    let (data_dir, account) = anemo.stop_keeping_data().await;
    anemo = Anemo::restore(data_dir, account);
    for (_, id) in &rooms {
        anemo
            .handle
            .send(ConversationCommand::OpenConversation(id.clone()));
        expect_timeline(&anemo, "the file still sending", id, |messages| {
            let message = messages.iter().find(|m| m.body == "all of it")?;
            (message.state == MessageState::Sending).then_some(())
        })
        .await;
    }
    status.store(0, Ordering::Relaxed);
    for file in &files {
        // Whoever opens the file meanwhile waits for it.
        let request = matrix_sdk::media::MediaRequestParameters {
            source: file.source.clone(),
            format: matrix_sdk::media::MediaFormat::File,
        };
        let media = other.client.media();
        let received = media.get_media_content(&request, false).await.unwrap();
        assert!(received == data, "the file came through whole");
    }
    // In whichever order.
    let mut going: Vec<&ConversationId> = rooms.iter().map(|(_, id)| id).collect();
    let mut progress = None;
    anemo
        .expect("the files sent", |e| {
            if let BackendEvent::Media(MediaEvent::UploadProgress { sent, total, .. }) = e {
                assert!(sent <= total);
                progress = Some(*total);
            }
            let BackendEvent::Timeline(TimelineEvent::TimelineReset {
                conversation,
                messages,
            }) = e
            else {
                return None;
            };
            let message = messages.iter().find(|m| m.body == "all of it")?;
            let file = message.attachment.as_ref()?;
            assert_eq!(file.spoiler.as_deref(), Some(""));
            let sent = message.state != MessageState::Sending;
            going.retain(|id| !(sent && *id == conversation));
            going.is_empty().then_some(())
        })
        .await;
    // How far they were was told meanwhile.
    assert_eq!(progress, Some(data.len() as u64));

    // One the server will not have after all is deleted.
    status.store(403, Ordering::Relaxed);
    let (_, id) = &rooms[0];
    send(&anemo, id);
    anemo
        .expect("why the file did not go", |e| match e {
            BackendEvent::Error(e) if e.contains("large.bin") => {
                assert!(e.contains("is deleted"), "{e}");
                Some(())
            }
            _ => None,
        })
        .await;
    expect_timeline(&anemo, "one file left", id, |messages| {
        let files = messages.iter().filter(|m| m.attachment.is_some()).count();
        (files == 1).then_some(())
    })
    .await;
    anemo.stop().await;
}
