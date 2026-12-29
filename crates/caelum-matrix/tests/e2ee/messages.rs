// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Sending messages of every kind, and acting on them.

use std::time::Duration;

use caelum_core::{
    AccountId, BackendCommand, BackendEvent, ConversationCommand, ConversationId, ImagePack,
    LoginRequest, MediaCommand, MediaEvent, Message, MessageCommand, MessageKind, MessageState,
    PackChange, PackUsage, Protocol, Reaction, RoomCommand, RoomEvent, StartMode, TimelineEvent,
};
use matrix_sdk::room::MessagesOptions;
use matrix_sdk::ruma::api::client::receipt::create_receipt::v3::ReceiptType;
use matrix_sdk::ruma::api::client::room::create_room;
use matrix_sdk::ruma::events::receipt::ReceiptThread;
use matrix_sdk::ruma::events::room::message::{
    MessageType, Relation, ReplacementMetadata, RoomMessageEventContent,
};
use matrix_sdk::ruma::events::{
    AnySyncMessageLikeEvent, AnySyncTimelineEvent, SyncMessageLikeEvent,
};

use crate::common::{self, STEP, in_front_of, login};
use crate::support::{
    Anemo, OtherDevice, PASSWORD, PIXEL_PNG, PNG, expect_listed, expect_timeline, friend_sees,
    homeserver, register, sent, unique,
};

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn reactions_replies_typing_and_read_receipts() {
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
    room.send(RoomMessageEventContent::text_plain("hello"))
        .await
        .unwrap();
    anemo
        .handle
        .send(ConversationCommand::OpenConversation(id.clone()));
    let hello = expect_timeline(&anemo, "hello", &id, |messages| {
        messages
            .iter()
            .find(|m| m.body == "hello")
            .map(|m| m.id.clone())
    })
    .await;

    anemo.handle.send(MessageCommand::ToggleReaction {
        conversation: id.clone(),
        message_id: hello.clone(),
        key: "👍".into(),
    });
    expect_timeline(&anemo, "own reaction", &id, |messages| {
        let message = messages.iter().find(|m| m.id == hello)?;
        (message.reactions
            == [Reaction {
                key: "👍".into(),
                own: true,
                others: Vec::new(),
            }])
        .then_some(())
    })
    .await;

    anemo.handle.send(MessageCommand::SendText {
        conversation: id.clone(),
        body: "hi back".into(),
        reply_to: Some(hello.clone()),
        mentions: Vec::new(),
        thread: None,
        preview: None,
    });
    expect_timeline(&anemo, "the reply, sent", &id, |messages| {
        let reply = messages.iter().find(|m| m.body == "hi back")?;
        let quoted = reply.reply_to.as_ref()?;
        assert_eq!(quoted.body, "hello");
        (reply.state == MessageState::Sent).then_some(())
    })
    .await;

    // The friend sees the reply as one, and the reaction.
    let reply_event = tokio::time::timeout(STEP, async {
        loop {
            let options = MessagesOptions::backward();
            let chunk = room.messages(options).await.unwrap().chunk;
            let reply = chunk.iter().find_map(|event| {
                let raw = event.raw().deserialize().ok()?;
                let AnySyncTimelineEvent::MessageLike(AnySyncMessageLikeEvent::RoomMessage(
                    SyncMessageLikeEvent::Original(message),
                )) = raw
                else {
                    return None;
                };
                let in_reply_to =
                    matches!(message.content.relates_to, Some(Relation::Reply { .. }));
                (message.content.body() == "hi back" && in_reply_to)
                    .then(|| message.event_id.clone())
            });
            if let Some(reply) = reply {
                break reply;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    })
    .await
    .expect("the friend never received the reply");

    room.typing_notice(true).await.unwrap();
    anemo
        .expect("friend typing", |e| match e {
            BackendEvent::Timeline(TimelineEvent::Typing {
                conversation,
                users,
            }) if *conversation == id => {
                (users.len() == 1 && users[0].contains(&friend)).then_some(())
            }
            _ => None,
        })
        .await;

    room.send_single_receipt(ReceiptType::Read, ReceiptThread::Unthreaded, reply_event)
        .await
        .unwrap();
    expect_timeline(&anemo, "the reply, read", &id, |messages| {
        let reply = messages.iter().find(|m| m.body == "hi back")?;
        (reply.state == MessageState::Read).then_some(())
    })
    .await;
    anemo.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn edit_and_delete_own_messages() {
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
    anemo
        .handle
        .send(ConversationCommand::OpenConversation(id.clone()));
    anemo.handle.send(MessageCommand::SendText {
        conversation: id.clone(),
        body: "teh typo".into(),
        reply_to: None,
        mentions: Vec::new(),
        thread: None,
        preview: None,
    });
    let typo = expect_timeline(&anemo, "the message, sent", &id, |messages| {
        let m = messages.iter().find(|m| m.body == "teh typo")?;
        (m.state == MessageState::Sent).then(|| m.id.clone())
    })
    .await;

    anemo.handle.send(MessageCommand::EditMessage {
        conversation: id.clone(),
        message_id: typo.clone(),
        body: "the typo, fixed".into(),
    });
    expect_timeline(&anemo, "the edit", &id, |messages| {
        let m = messages.iter().find(|m| m.id == typo)?;
        (m.body == "the typo, fixed" && m.edited).then_some(())
    })
    .await;

    // The friend receives a replacement event.
    find_in_room(&room, "the friend never saw the edit", |message| {
        matches!(message.content.relates_to, Some(Relation::Replacement(_)))
    })
    .await;

    // Both versions are there to look at, but not what someone else made up.
    let event_id = expect_timeline(&anemo, "the edit's message", &id, |messages| {
        messages.iter().find(|m| m.id == typo)?.event_id.clone()
    })
    .await;
    let made_up = RoomMessageEventContent::text_plain("something else").make_replacement(
        ReplacementMetadata::new(event_id.as_str().try_into().unwrap(), None),
    );
    room.send(made_up).await.unwrap();
    anemo.handle.send(MessageCommand::ListRevisions {
        conversation: id.clone(),
        event_id: event_id.clone(),
    });
    let said = anemo
        .expect("what the message said", |e| match e {
            BackendEvent::Timeline(TimelineEvent::Revisions {
                message, result, ..
            }) if *message == event_id => Some(result.clone().unwrap()),
            _ => None,
        })
        .await;
    let texts: Vec<_> = said.iter().map(|said| said.body.as_deref()).collect();
    assert_eq!(texts, [Some("teh typo"), Some("the typo, fixed")]);
    assert!(said[0].timestamp_ms <= said[1].timestamp_ms);

    anemo.handle.send(MessageCommand::DeleteMessage {
        conversation: id.clone(),
        message_id: typo.clone(),
        reason: None,
    });
    expect_timeline(&anemo, "the deletion", &id, |messages| {
        let m = messages.iter().find(|m| m.id == typo)?;
        (m.kind == MessageKind::Redacted).then_some(())
    })
    .await;

    // On the server the original is now redacted.
    tokio::time::timeout(STEP, async {
        loop {
            let chunk = room
                .messages(MessagesOptions::backward())
                .await
                .unwrap()
                .chunk;
            let redacted = chunk.iter().any(|event| {
                matches!(
                    event.raw().deserialize(),
                    Ok(AnySyncTimelineEvent::MessageLike(
                        AnySyncMessageLikeEvent::RoomMessage(SyncMessageLikeEvent::Redacted(_))
                    ))
                )
            });
            if redacted {
                break;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    })
    .await
    .expect("the message was never redacted on the server");
}

/// Waits until a message in the room's recent history matches.
async fn find_in_room(
    room: &matrix_sdk::Room,
    what: &str,
    want: impl Fn(
        &matrix_sdk::ruma::events::OriginalSyncMessageLikeEvent<RoomMessageEventContent>,
    ) -> bool,
) {
    tokio::time::timeout(STEP, async {
        loop {
            let chunk = room
                .messages(MessagesOptions::backward())
                .await
                .unwrap()
                .chunk;
            let found = chunk.iter().any(|event| {
                matches!(
                    event.raw().deserialize(),
                    Ok(AnySyncTimelineEvent::MessageLike(
                        AnySyncMessageLikeEvent::RoomMessage(SyncMessageLikeEvent::Original(m))
                    )) if want(&m)
                )
            });
            if found {
                break;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{what}"));
}

/// A room's image pack offers its pictures as custom emoji, written as
/// `:shortcode:`, reacted with and shown alone, and as stickers.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn custom_emoji_and_stickers_from_the_rooms_pack() {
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
    let blob = other
        .client
        .media()
        .upload(&mime::IMAGE_PNG, PNG.to_vec(), None)
        .await
        .unwrap()
        .content_uri
        .to_string();
    room.send_state_event_raw(
        "m.room.image_pack",
        "",
        serde_json::json!({
            "pack": { "display_name": "Blobs" },
            "images": {
                "blob": {
                    "url": blob,
                    "body": "a blob",
                    "info": { "w": 1, "h": 1, "mimetype": "image/png", "size": PNG.len() },
                },
            },
        }),
    )
    .await
    .unwrap();
    let id = ConversationId(room.room_id().to_string());
    let anemo = Anemo::sign_in(&hs, &me);
    anemo.handle.send(RoomCommand::Join {
        target: id.0.clone(),
        via: Vec::new(),
        reason: None,
    });
    assert_eq!(anemo.ready("joined the room").await, id);
    anemo
        .handle
        .send(ConversationCommand::OpenConversation(id.clone()));

    // The pack arrives with the room's state.
    let mut packs = Vec::new();
    for _ in 0..40 {
        anemo.handle.send(MediaCommand::ListImagePacks(id.clone()));
        packs = anemo
            .expect("the room's packs", |e| match e {
                BackendEvent::Media(MediaEvent::ImagePacks {
                    conversation,
                    packs,
                    can_create: false,
                }) if *conversation == id => Some(packs.clone()),
                _ => None,
            })
            .await;
        if !packs.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let [pack] = packs.as_slice() else {
        panic!("one pack: {packs:?}");
    };
    assert_eq!(pack.name, "Blobs");
    // The room is the friend's.
    assert_eq!((pack.can_edit, pack.everywhere), (false, Some(false)));
    assert_eq!(
        pack.images,
        [caelum_core::PackImage {
            shortcode: "blob".into(),
            body: "a blob".into(),
            key: blob.clone(),
            emoticon: true,
            sticker: true,
        }]
    );
    anemo.handle.send(MediaCommand::FetchImage(blob.clone()));
    anemo
        .expect("the blob's picture", |e| match e {
            BackendEvent::Media(MediaEvent::Avatar { key, result }) if *key == blob => {
                assert!(
                    result.as_ref().is_ok_and(|bytes| !bytes.is_empty()),
                    "{result:?}"
                );
                Some(())
            }
            _ => None,
        })
        .await;

    // Written as its shortcode, the emoji goes as its picture.
    anemo.handle.send(MessageCommand::SendText {
        conversation: id.clone(),
        body: "nice :blob: at 10:30".into(),
        reply_to: None,
        mentions: Vec::new(),
        thread: None,
        preview: None,
    });
    let html = friend_sees(&room, "the custom emoji", |event| match event {
        AnySyncMessageLikeEvent::RoomMessage(SyncMessageLikeEvent::Original(m))
            if m.content.body() == "nice :blob: at 10:30" =>
        {
            match m.content.msgtype {
                MessageType::Text(text) => Some(text.formatted.unwrap().body),
                _ => None,
            }
        }
        _ => None,
    })
    .await;
    assert!(
        html.contains(&format!(
            "<img data-mx-emoticon src=\"{blob}\" alt=\":blob:\""
        )),
        "{html}"
    );

    // The friend's custom emoji alone shows as its picture.
    room.send(RoomMessageEventContent::text_html(
        ":blob:",
        format!("<img data-mx-emoticon src=\"{blob}\" alt=\":blob:\" height=\"32\">"),
    ))
    .await
    .unwrap();
    let alone = expect_timeline(&anemo, "the friend's custom emoji", &id, |messages| {
        let m = messages.iter().find(|m| !m.own && m.body == ":blob:")?;
        let shown: Vec<(String, String)> = m
            .formatted
            .as_ref()?
            .only_emoticons()?
            .into_iter()
            .map(|(key, text)| (key.to_owned(), text.to_owned()))
            .collect();
        Some((m.id.clone(), shown))
    })
    .await;
    assert_eq!(alone.1, [(blob.clone(), ":blob:".to_owned())]);

    // A picture in the text, and a formula.
    room.send(RoomMessageEventContent::text_html(
        "a photo of x^2",
        format!("<img src=\"{blob}\" alt=\"a photo\"> of <span data-mx-maths=\"x^2\">x^2</span>"),
    ))
    .await
    .unwrap();
    expect_timeline(
        &anemo,
        "the friend's picture and formula",
        &id,
        |messages| {
            use caelum_core::markup::Style;
            let m = messages.iter().find(|m| m.body == "a photo of x^2")?;
            let blocks = &m.formatted.as_ref()?.blocks;
            assert!(
                matches!(blocks[0].figure(), Some(Style::Picture(picture)) if picture.key == blob),
                "{blocks:?}"
            );
            let math =
                |style: &Style| matches!(style, Style::Math(formula) if formula.tex == "x^2");
            assert!(blocks[1].spans.iter().any(|span| math(&span.style)));
            Some(())
        },
    )
    .await;
    anemo.handle.send(MediaCommand::FetchPicture(blob.clone()));
    anemo
        .expect("the picture in the text", |e| match e {
            BackendEvent::Media(MediaEvent::Avatar { key, result }) if *key == blob => {
                assert!(result.is_ok(), "{result:?}");
                Some(())
            }
            _ => None,
        })
        .await;

    // Reacting with it.
    anemo.handle.send(MessageCommand::ToggleReaction {
        conversation: id.clone(),
        message_id: alone.0.clone(),
        key: blob.clone(),
    });
    let reacted = friend_sees(&room, "the reaction", |event| match event {
        AnySyncMessageLikeEvent::Reaction(SyncMessageLikeEvent::Original(r)) => {
            Some(r.content.relates_to.key)
        }
        _ => None,
    })
    .await;
    assert_eq!(reacted, blob);

    // And sending it as a sticker, to answer what the friend wrote.
    anemo.handle.send(MessageCommand::SendSticker {
        conversation: id.clone(),
        pack: pack.id.clone(),
        shortcode: "blob".into(),
        reply_to: Some(alone.0.clone()),
        thread: None,
    });
    let (body, url, width, answers) = friend_sees(&room, "the sticker", |event| match event {
        AnySyncMessageLikeEvent::Sticker(SyncMessageLikeEvent::Original(sticker)) => {
            let url = match sticker.content.source {
                matrix_sdk::ruma::events::sticker::StickerMediaSource::Plain(url) => {
                    url.to_string()
                }
                _ => String::new(),
            };
            let answers = match sticker.content.relates_to {
                Some(Relation::Reply(reply)) => Some(reply.in_reply_to.event_id),
                _ => None,
            };
            let width = sticker.content.info.width;
            Some((sticker.content.body, url, width, answers))
        }
        _ => None,
    })
    .await;
    assert_eq!((body.as_str(), url.as_str()), ("a blob", blob.as_str()));
    assert_eq!(width, Some(1u32.into()));
    let quoted = expect_timeline(&anemo, "the sticker, sent", &id, |messages| {
        let sticker = |m: &&Message| m.own && m.attachment.as_ref().is_some_and(|a| a.sticker);
        let sticker = messages.iter().find(sticker)?;
        sticker.event_id.as_ref()?;
        Some((sticker.reply_to.clone()?, answers.clone()))
    })
    .await;
    assert_eq!(quoted.0.id, quoted.1.map(|id| id.to_string()));
    assert_eq!(quoted.0.body, ":blob:");
    anemo.stop().await;
}

/// A shared place shows as one, as does the one someone shares live, and
/// the user's own goes as others read it.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn places_are_shared() {
    use matrix_sdk::ruma::events::location::AssetType;
    let hs = homeserver();
    let me = unique("me");
    let friend = unique("friend");
    register(&hs, &me).await;
    register(&hs, &friend).await;
    let other = OtherDevice::sign_in(&hs, &friend).await;
    let my_id = format!("@{me}:{}", other.client.user_id().unwrap().server_name());
    let mut request = create_room::v3::Request::new();
    request.invite = vec![my_id.as_str().try_into().unwrap()];
    request.preset = Some(create_room::v3::RoomPreset::PrivateChat);
    let room = other.client.create_room(request).await.unwrap();
    let id = ConversationId(room.room_id().to_string());
    let anemo = Anemo::sign_in(&hs, &me);
    anemo.handle.send(RoomCommand::Join {
        target: id.0.clone(),
        via: Vec::new(),
        reason: None,
    });
    assert_eq!(anemo.ready("joined the room").await, id);
    anemo
        .handle
        .send(ConversationCommand::OpenConversation(id.clone()));

    room.send_raw(
        "m.room.message",
        serde_json::json!({
            "msgtype": "m.location",
            "body": "Location: the gate at geo:52.5163,13.3777;u=20",
            "geo_uri": "geo:52.5163,13.3777;u=20",
            "org.matrix.msc3488.location": {
                "uri": "geo:52.5163,13.3777;u=20",
                "description": "the gate",
            },
        }),
    )
    .await
    .unwrap();
    let place = expect_timeline(&anemo, "the friend's place", &id, |messages| {
        messages.iter().filter(|m| !m.own).find_map(Message::place)
    })
    .await;
    assert_eq!(place.uri(), "geo:52.5163,13.3777;u=20");
    assert_eq!(place.preview(), "Location: the gate");
    assert_eq!(place.live_until, None);

    anemo.handle.send(MessageCommand::SendLocation {
        conversation: id.clone(),
        location: caelum_core::Location {
            description: Some("lunch".into()),
            ..caelum_core::Location::new(48.2, 16.37).unwrap()
        },
        own: false,
        thread: None,
    });
    let sent = friend_sees(&room, "the user's place", |event| match event {
        AnySyncMessageLikeEvent::RoomMessage(SyncMessageLikeEvent::Original(m)) => {
            match m.content.msgtype {
                MessageType::Location(place) if place.geo_uri == "geo:48.2,16.37" => Some(place),
                _ => None,
            }
        }
        _ => None,
    })
    .await;
    assert_eq!(sent.body, "Location: lunch (geo:48.2,16.37)");
    assert_eq!(sent.asset_type(), AssetType::Pin);

    // The friend shares where they go, then stops.
    room.start_live_location_share(600_000, None).await.unwrap();
    let live = |place: caelum_core::Location| place.live_until.map(|until| (place, until));
    // Their device has to hear of its own start first.
    for _ in 0..40 {
        if room
            .send_location_beacon("geo:1,2".to_owned())
            .await
            .is_ok()
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let (place, until) = expect_timeline(&anemo, "the friend, live", &id, |messages| {
        messages.iter().filter_map(|m| m.place()).find_map(live)
    })
    .await;
    assert_eq!(place.uri(), "geo:1,2");
    let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_millis() as i64;
    assert!(until > now + 500_000, "{until}");
    room.send_location_beacon("geo:1,3".to_owned())
        .await
        .unwrap();
    expect_timeline(&anemo, "the friend, further on", &id, |messages| {
        let (place, _) = messages.iter().filter_map(|m| m.place()).find_map(live)?;
        (place.uri() == "geo:1,3").then_some(())
    })
    .await;
    room.stop_live_location_share().await.unwrap();
    expect_timeline(&anemo, "the friend, no longer", &id, |messages| {
        let (_, until) = messages.iter().filter_map(|m| m.place()).find_map(live)?;
        (until == 0).then_some(())
    })
    .await;
    anemo.stop().await;
}

/// The user shares where they go: the friend sees it start, move and stop,
/// also over a restart, and the device is followed only meanwhile.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn the_user_shares_where_they_go() {
    use caelum_core::{Following, LiveShare, Location};
    use matrix_sdk::ruma::events::StateEventType;
    use matrix_sdk::ruma::events::beacon_info::BeaconInfoEventContent;
    use std::sync::{Arc, Mutex};
    type Places = async_channel::Sender<Result<Location, String>>;

    let hs = homeserver();
    let me = unique("me");
    let friend = unique("friend");
    register(&hs, &me).await;
    register(&hs, &friend).await;
    let other = OtherDevice::sign_in(&hs, &friend).await;
    let my_id = format!("@{me}:{}", other.client.user_id().unwrap().server_name());
    let mut request = create_room::v3::Request::new();
    request.invite = vec![my_id.as_str().try_into().unwrap()];
    request.preset = Some(create_room::v3::RoomPreset::PrivateChat);
    let room = other.client.create_room(request).await.unwrap();
    let id = ConversationId(room.room_id().to_string());

    // A device that is where the test says, while it is followed.
    let device: Arc<Mutex<Option<Places>>> = Arc::default();
    let follower: caelum_core::LocationFollower = {
        let device = device.clone();
        Arc::new(move || {
            let (sender, places) = async_channel::unbounded();
            sender
                .try_send(Ok(Location::new(52.5, 13.4).unwrap()))
                .unwrap();
            *device.lock().unwrap() = Some(sender);
            let device = device.clone();
            Following::new(places, move || *device.lock().unwrap() = None)
        })
    };
    let start = |dir: tempfile::TempDir, account, mode| {
        let backend = common::Anemo::start_with(dir.path(), account, mode, |ctx| {
            ctx.follow_location = Some(follower.clone())
        });
        Anemo { backend, dir }
    };
    let shares = |event: &BackendEvent| match event {
        BackendEvent::Timeline(TimelineEvent::LiveShares(shares)) => Some(shares.clone()),
        _ => None,
    };
    let running = |event: &BackendEvent| match &shares(event)?[..] {
        [
            LiveShare {
                conversation,
                until_ms: Some(until),
            },
        ] if *conversation == id => Some(*until),
        _ => None,
    };
    let sign_in = StartMode::Login(LoginRequest {
        password: PASSWORD.into(),
        ..login(&hs, &me)
    });
    let account = AccountId::generate(Protocol::Matrix);
    let anemo = start(tempfile::tempdir().unwrap(), account, sign_in);
    anemo.handle.send(RoomCommand::Join {
        target: id.0.clone(),
        via: Vec::new(),
        reason: None,
    });
    assert_eq!(anemo.ready("joined the room").await, id);
    anemo
        .handle
        .send(ConversationCommand::OpenConversation(id.clone()));

    let share = || MessageCommand::StartLiveLocation {
        conversation: id.clone(),
        duration_ms: 600_000,
    };
    // Members may not, unless the room lets them.
    anemo.handle.send(share());
    let refused = anemo
        .expect("why not", |e| match e {
            BackendEvent::Error(problem) => Some(problem.clone()),
            _ => None,
        })
        .await;
    assert!(refused.contains("permissions"), "{refused}");
    assert!(device.lock().unwrap().is_none());
    // The room's creator needs no level of their own.
    let levels = serde_json::json!({
        "events": { "org.matrix.msc3672.beacon_info": 0 },
    });
    room.send_state_event_raw("m.room.power_levels", "", levels)
        .await
        .unwrap();
    // Their device has to hear of that.
    let until = tokio::time::timeout(STEP, async {
        loop {
            anemo.handle.send(share());
            let begun = anemo
                .expect("the share, or why not", |e| match e {
                    BackendEvent::Error(_) => Some(None),
                    e => running(e).map(Some),
                })
                .await;
            if let Some(until) = begun {
                return until;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    })
    .await
    .expect("the room lets the user share");
    let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_millis() as i64;
    assert!((now + 500_000..now + 610_000).contains(&until), "{until}");

    let place = async |what: &str, uri: &str| {
        friend_sees(&room, what, |event| match event {
            AnySyncMessageLikeEvent::Beacon(SyncMessageLikeEvent::Original(beacon)) => {
                (beacon.content.location.uri == uri).then_some(beacon.content.relates_to.event_id)
            }
            _ => None,
        })
        .await
    };
    let info = async || {
        let content = room
            .client()
            .send(
                matrix_sdk::ruma::api::client::state::get_state_event_for_key::v3::Request::new(
                    room.room_id().to_owned(),
                    StateEventType::BeaconInfo,
                    my_id.clone(),
                ),
            )
            .await
            .unwrap()
            .into_content();
        content
            .deserialize_as_unchecked::<BeaconInfoEventContent>()
            .unwrap()
    };
    let beacon = place("where the user is", "geo:52.5,13.4").await;
    assert!(info().await.is_live());
    // The user sees it as well.
    expect_timeline(&anemo, "the own live location", &id, |messages| {
        let mut places = messages.iter().filter(|m| m.own).filter_map(|m| m.place());
        places.find(|p| p.live_until == Some(until)).map(|_| ())
    })
    .await;
    let go = |to: f64| {
        let device = device.lock().unwrap();
        let device = device.as_ref().expect("the device is followed");
        device.try_send(Ok(Location::new(to, 13.4).unwrap()))
    };
    // Not before a while has passed since the last place.
    tokio::time::sleep(Duration::from_secs(11)).await;
    go(52.6).unwrap();
    assert_eq!(place("the next place", "geo:52.6,13.4").await, beacon);

    // It goes on after a restart, as the same share.
    let (dir, account) = anemo.stop_keeping_data().await;
    assert!(device.lock().unwrap().is_none());
    let anemo = start(dir, account, StartMode::Restore);
    let again = anemo.expect("the share goes on", running).await;
    assert_eq!(again, until);
    tokio::time::sleep(Duration::from_secs(11)).await;
    go(52.7).unwrap();
    assert_eq!(place("after the restart", "geo:52.7,13.4").await, beacon);

    let stop = async || {
        anemo
            .handle
            .send(MessageCommand::StopLiveLocation(id.clone()));
        anemo
            .expect("no more shares", |e| shares(e)?.is_empty().then_some(()))
            .await;
    };
    stop().await;
    let ended = async |what: &str| {
        tokio::time::timeout(STEP, async {
            while info().await.live {
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("{what}"))
    };
    ended("the share never ended").await;
    assert!(device.lock().unwrap().is_none());

    // Another can begin, also while the room is being told of the end.
    anemo.handle.send(share());
    anemo.expect("another share", running).await;
    stop().await;
    anemo.handle.send(share());
    anemo.expect("one right after it", running).await;

    // Signing out ends one too.
    assert!(info().await.is_live());
    anemo.handle.send(BackendCommand::Logout);
    ended("signing out left the share").await;
}

/// Packs are made and changed in the user's room, used in another once
/// enabled everywhere, and removed.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn image_packs_are_made_changed_and_removed() {
    let hs = homeserver();
    let me = unique("me");
    register(&hs, &me).await;
    let other = OtherDevice::sign_in(&hs, &me).await;
    let mut rooms = Vec::new();
    for name in ["Studio", "Elsewhere"] {
        let mut request = create_room::v3::Request::new();
        request.name = Some(name.to_owned());
        let room = other.client.create_room(request).await.unwrap();
        rooms.push(ConversationId(room.room_id().to_string()));
    }
    let [studio, elsewhere] = rooms.as_slice() else {
        unreachable!()
    };
    let anemo = Anemo::sign_in(&hs, &me);
    let mut missing = rooms.clone();
    anemo
        .expect("the rooms", |e| {
            match e {
                BackendEvent::Room(RoomEvent::ConversationsReset(list)) => {
                    missing.retain(|id| list.iter().all(|c| c.id != *id));
                }
                BackendEvent::Room(RoomEvent::ConversationUpserted(c)) => {
                    missing.retain(|id| *id != c.id);
                }
                _ => {}
            }
            missing.is_empty().then_some(())
        })
        .await;
    let pictures = tempfile::tempdir().unwrap();
    let picture = |name: &str| {
        let path = pictures.path().join(name);
        std::fs::write(&path, PNG).unwrap();
        path
    };
    // The packs a room can use after a change to them, and whether the user
    // can make some there.
    let listed = async |id: &ConversationId| {
        anemo
            .expect("the packs", |e| match e {
                BackendEvent::Media(MediaEvent::ImagePacks {
                    conversation,
                    packs,
                    can_create,
                }) if conversation == id => Some((packs.clone(), *can_create)),
                BackendEvent::Media(MediaEvent::PackFailed(e)) => panic!("{e}"),
                _ => None,
            })
            .await
    };
    let codes = |pack: &ImagePack| -> Vec<String> {
        pack.images.iter().map(|i| i.shortcode.clone()).collect()
    };
    // The room may take a moment to come with the sync.
    for _ in 0..40 {
        anemo
            .handle
            .send(MediaCommand::ListImagePacks(studio.clone()));
        if listed(studio).await == (Vec::new(), true) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }

    anemo.handle.send(MediaCommand::CreatePack {
        conversation: studio.clone(),
        name: "Our cats".into(),
        pictures: vec![picture("cat wave.png"), picture("tea.png")],
    });
    let (packs, can_create) = listed(studio).await;
    assert!(can_create);
    assert_eq!(packs.len(), 1);
    assert_eq!(packs[0].name, "Our cats");
    assert_eq!(codes(&packs[0]), ["cat_wave", "tea"]);
    assert_eq!(
        (packs[0].can_edit, packs[0].everywhere),
        (true, Some(false))
    );
    let pack = packs[0].id.clone();

    // Sent at once, each change starts from the one before.
    let change = |change| MediaCommand::ChangePack {
        conversation: studio.clone(),
        pack: pack.clone(),
        change,
    };
    for next in [
        PackChange::Rename("Cats".into()),
        PackChange::AddPictures(vec![picture("tea.png")]),
        PackChange::RemovePicture("tea".into()),
        PackChange::RenamePicture {
            shortcode: "tea-2".into(),
            to: ":green tea:".into(),
        },
        PackChange::UseEverywhere(true),
        PackChange::SetAvatar(Some(picture("cats.png"))),
        PackChange::SetUsage(PackUsage::Stickers),
    ] {
        anemo.handle.send(change(next));
    }
    let mut packs = Vec::new();
    for _ in 0..7 {
        packs = listed(studio).await.0;
    }
    assert_eq!(packs.len(), 1, "{packs:?}");
    assert_eq!(packs[0].name, "Cats");
    assert_eq!(codes(&packs[0]), ["cat_wave", "green_tea"]);
    assert_eq!(packs[0].everywhere, Some(true));
    assert!(packs[0].own_avatar && packs[0].avatar.is_some());
    assert_eq!(packs[0].usage, Some(PackUsage::Stickers));
    assert!(packs[0].images.iter().all(|i| i.sticker && !i.emoticon));
    // And both taken back.
    anemo.handle.send(change(PackChange::SetAvatar(None)));
    let (bare, _) = listed(studio).await;
    assert!(!bare[0].own_avatar && bare[0].avatar.is_none());
    anemo
        .handle
        .send(change(PackChange::SetUsage(PackUsage::Both)));
    let (both, _) = listed(studio).await;
    assert_eq!(both[0].usage, Some(PackUsage::Both));
    assert!(both[0].images.iter().all(|i| i.sticker && i.emoticon));

    // The other room has it now, until it is removed.
    let list = MediaCommand::ListImagePacks(elsewhere.clone());
    anemo.handle.send(list.clone());
    let (there, _) = listed(elsewhere).await;
    assert_eq!(there.len(), 1);
    assert_eq!(there[0].id, pack);
    anemo.handle.send(change(PackChange::Remove));
    assert_eq!(listed(studio).await.0, []);
    anemo.handle.send(list);
    assert_eq!(listed(elsewhere).await.0, []);
    anemo.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn forwarding_messages() {
    let hs = homeserver();
    let me = unique("me");
    register(&hs, &me).await;
    let anemo = Anemo::sign_in(&hs, &me);
    let mut rooms = Vec::new();
    for name in ["From here", "To there"] {
        anemo.handle.send(RoomCommand::CreateRoom {
            name: name.into(),
            private: true,
            invite: vec![],
            space: None,
        });
        rooms.push(
            anemo
                .expect("a new room", |e| match e {
                    BackendEvent::Room(RoomEvent::ConversationReady(id)) => Some(id.clone()),
                    _ => None,
                })
                .await,
        );
    }
    let (from, to) = (rooms[0].clone(), rooms[1].clone());
    anemo
        .handle
        .send(ConversationCommand::OpenConversation(from.clone()));
    anemo.handle.send(MessageCommand::SendText {
        conversation: from.clone(),
        body: "**Seeds** are in".into(),
        reply_to: None,
        mentions: vec![],
        thread: None,
        preview: None,
    });
    let dir = tempfile::tempdir().unwrap();
    let notes = dir.path().join("notes.txt");
    std::fs::write(&notes, "hello file").unwrap();
    anemo.handle.send(MessageCommand::SendFile {
        conversation: from.clone(),
        path: notes.clone(),
        caption: String::new(),
        spoiler: Some(String::new()),
        reply_to: None,
        mentions: Vec::new(),
        thread: None,
    });
    let (text, file) = expect_timeline(&anemo, "both sent", &from, |messages| {
        let sent = |m: &&Message| m.state == MessageState::Sent;
        Some((
            messages
                .iter()
                .filter(sent)
                .find(|m| m.body == "**Seeds** are in")?
                .clone(),
            messages
                .iter()
                .filter(sent)
                .find(|m| m.attachment.as_ref().is_some_and(|a| a.name == "notes.txt"))?
                .clone(),
        ))
    })
    .await;
    // What is hidden stays so in the copy.
    let hidden = |m: &Message| m.attachment.clone().unwrap().spoiler;
    assert_eq!(hidden(&file).as_deref(), Some(""));
    for message in [&text, &file] {
        anemo.handle.send(MessageCommand::Forward {
            conversation: from.clone(),
            message_id: message.id.clone(),
            to: to.clone(),
        });
    }
    anemo
        .handle
        .send(ConversationCommand::OpenConversation(to.clone()));
    let copy = expect_timeline(&anemo, "both forwarded", &to, |messages| {
        let sent = |m: &&Message| m.own && m.state == MessageState::Sent && m.encrypted;
        messages
            .iter()
            .filter(sent)
            .find(|m| m.body == "**Seeds** are in")?;
        Some(
            messages
                .iter()
                .filter(sent)
                .find(|m| m.attachment.as_ref().is_some_and(|a| a.name == "notes.txt"))?
                .clone(),
        )
    })
    .await;
    assert_eq!(hidden(&copy).as_deref(), Some(""));
    anemo.handle.send(MediaCommand::FetchMedia {
        conversation: to.clone(),
        message_id: copy.id.clone(),
        thumbnail: false,
    });
    let bytes = anemo
        .expect("the forwarded file", |e| match e {
            BackendEvent::Media(MediaEvent::Media {
                message_id, result, ..
            }) if *message_id == copy.id => Some(result.clone()),
            _ => None,
        })
        .await
        .expect("download");
    assert_eq!(bytes.as_slice(), b"hello file");
    anemo.stop().await;
}

/// Stickers and polls go on as what they are: a sticker with the picture of
/// its sender's pack, and a poll without the votes it got.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn forwarding_stickers_and_polls() {
    use matrix_sdk::ruma::events::sticker::StickerEventContent;

    let hs = homeserver();
    let me = unique("me");
    let friend = unique("friend");
    register(&hs, &me).await;
    register(&hs, &friend).await;
    let other = OtherDevice::sign_in(&hs, &friend).await;
    let my_id = format!("@{me}:{}", other.client.user_id().unwrap().server_name());
    let mut create = create_room::v3::Request::new();
    create.name = Some("From here".into());
    create.invite = vec![my_id.as_str().try_into().unwrap()];
    let room = other.client.create_room(create).await.unwrap();
    let from = ConversationId(room.room_id().to_string());
    let anemo = Anemo::sign_in(&hs, &me);
    anemo.handle.send(RoomCommand::Join {
        target: from.0.clone(),
        via: Vec::new(),
        reason: None,
    });
    assert_eq!(anemo.ready("joined").await, from);
    anemo.handle.send(RoomCommand::CreateRoom {
        name: "To there".into(),
        private: true,
        invite: Vec::new(),
        space: None,
    });
    let to = anemo.ready("a room").await;
    anemo
        .handle
        .send(ConversationCommand::OpenConversation(from.clone()));

    let uploaded = other.client.media();
    let uploaded = uploaded
        .upload(&"image/png".parse().unwrap(), PIXEL_PNG.to_vec(), None)
        .await
        .unwrap();
    let mut info = matrix_sdk::ruma::events::room::ImageInfo::new();
    info.mimetype = Some("image/png".into());
    let sticker = StickerEventContent::new("A wave".into(), info, uploaded.content_uri);
    room.send(sticker).await.unwrap();
    anemo.handle.send(MessageCommand::CreatePoll {
        conversation: from.clone(),
        poll: caelum_core::NewPoll {
            question: "Lunch?".into(),
            answers: vec!["Soup".into(), "Bread".into()],
            max_selections: 2,
            disclosed: true,
        },
        thread: None,
    });
    let is_sticker = |m: &&Message| m.attachment.as_ref().is_some_and(|a| a.sticker);
    let (sticker, poll) = expect_timeline(&anemo, "both", &from, |messages| {
        let sent = |m: &&Message| m.state == MessageState::Sent && m.poll.is_some();
        Some((
            messages.iter().find(is_sticker)?.id.clone(),
            messages.iter().find(sent)?.clone(),
        ))
    })
    .await;
    let answer = poll.poll.as_ref().unwrap().answers[0].id.clone();
    anemo.handle.send(MessageCommand::VotePoll {
        conversation: from.clone(),
        message_id: poll.id.clone(),
        answers: vec![answer],
    });
    expect_timeline(&anemo, "the vote", &from, |messages| {
        let mut polls = messages.iter().filter_map(|m| m.poll.as_ref());
        polls.any(|p| p.voters == 1).then_some(())
    })
    .await;

    for message_id in [sticker, poll.id] {
        anemo.handle.send(MessageCommand::Forward {
            conversation: from.clone(),
            message_id,
            to: to.clone(),
        });
    }
    anemo
        .handle
        .send(ConversationCommand::OpenConversation(to.clone()));
    let (sticker, poll) = expect_timeline(&anemo, "both forwarded", &to, |messages| {
        let mut sent = messages
            .iter()
            .filter(|m| m.own && m.state == MessageState::Sent && m.encrypted);
        Some((
            sent.clone().find(is_sticker)?.clone(),
            sent.find_map(|m| m.poll.clone())?,
        ))
    })
    .await;
    assert_eq!(sticker.attachment.unwrap().name, "A wave");
    let texts: Vec<_> = poll.answers.iter().map(|a| a.text.as_str()).collect();
    assert_eq!(
        (poll.question.as_str(), texts),
        ("Lunch?", vec!["Soup", "Bread"])
    );
    assert_eq!((poll.max_selections, poll.disclosed), (2, true));
    assert_eq!(poll.voters, 0);
    anemo.handle.send(MediaCommand::FetchMedia {
        conversation: to.clone(),
        message_id: sticker.id.clone(),
        thumbnail: false,
    });
    let bytes = anemo
        .expect("the sticker's picture", |e| match e {
            BackendEvent::Media(MediaEvent::Media {
                message_id, result, ..
            }) if *message_id == sticker.id => Some(result.clone()),
            _ => None,
        })
        .await
        .expect("download");
    assert_eq!(bytes.as_slice(), PIXEL_PNG);
    anemo.stop().await;
}

/// Someone starts a poll by its name in the specification, corrects it and
/// ends it; the user's vote in it goes by that name too.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn polls_by_their_stable_name_are_shown_and_answered() {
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

    let text = |text: &str| serde_json::json!([{ "body": text }]);
    let poll = |question: &str| {
        serde_json::json!({
            "m.text": text(question),
            "m.poll": {
                "kind": "m.disclosed",
                "max_selections": 1,
                "question": { "m.text": text(question) },
                "answers": [
                    { "m.id": "soup", "m.text": text("Soup") },
                    { "m.id": "rice", "m.text": text("Rice") },
                ],
            },
        })
    };
    let start = room
        .send_raw("m.poll.start", poll("Lunch?"))
        .await
        .unwrap()
        .response
        .event_id;
    expect_listed(
        &anemo,
        "the poll as the latest message",
        &id,
        Some(&|c| {
            c.last_message
                .as_ref()
                .is_some_and(|m| m.contains("Lunch?"))
        }),
    )
    .await;
    anemo
        .handle
        .send(ConversationCommand::OpenConversation(id.clone()));
    let the_poll = |messages: &[Message]| {
        let polls: Vec<&Message> = messages.iter().filter(|m| m.poll.is_some()).collect();
        assert!(polls.len() <= 1, "{polls:?}");
        polls.first().map(|m| (*m).clone())
    };
    let shown = expect_timeline(&anemo, "the poll", &id, the_poll).await;
    let asked = shown.poll.unwrap();
    assert_eq!(asked.question, "Lunch?");
    assert!(asked.disclosed && !asked.ended);
    assert_eq!(asked.answers[1].text, "Rice");

    let mut edit = poll("Dinner?");
    edit["m.relates_to"] = serde_json::json!({ "rel_type": "m.replace", "event_id": start });
    edit["m.new_content"] = poll("Dinner?");
    room.send_raw("m.poll.start", edit).await.unwrap();
    expect_timeline(&anemo, "the corrected poll", &id, |messages| {
        (the_poll(messages)?.poll?.question == "Dinner?").then_some(())
    })
    .await;

    let about = serde_json::json!({ "rel_type": "m.reference", "event_id": start });
    let vote = serde_json::json!({ "m.selections": ["soup"], "m.relates_to": about });
    room.send_raw("m.poll.response", vote).await.unwrap();
    anemo.handle.send(MessageCommand::VotePoll {
        conversation: id.clone(),
        message_id: shown.id,
        answers: vec!["rice".into()],
    });
    expect_timeline(&anemo, "both votes", &id, |messages| {
        let poll = the_poll(messages)?.poll?;
        let votes: Vec<_> = poll.answers.iter().map(|a| (a.votes, a.own)).collect();
        (votes == [(1, false), (1, true)]).then_some(())
    })
    .await;
    // The vote as others get it.
    let answered = tokio::time::timeout(STEP, async {
        loop {
            other.client.sync_once(Default::default()).await.unwrap();
            let messages = room.messages(MessagesOptions::backward()).await.unwrap();
            let vote = messages.chunk.iter().find_map(|e| {
                let json: serde_json::Value = e.raw().deserialize_as_unchecked().unwrap();
                (json["type"] == "m.poll.response" && json["sender"] == my_id.as_str())
                    .then_some(json)
            });
            if let Some(vote) = vote {
                break vote;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    })
    .await
    .expect("the friend never received the vote");
    assert_eq!(
        answered["content"]["m.selections"],
        serde_json::json!(["rice"])
    );

    let end = serde_json::json!({ "m.text": text("Over"), "m.relates_to": about });
    room.send_raw("m.poll.end", end).await.unwrap();
    expect_timeline(&anemo, "the end", &id, |messages| {
        the_poll(messages)?.poll?.ended.then_some(())
    })
    .await;

    // One the user started with another client is changed by that name.
    let mine = OtherDevice::sign_in(&hs, &me).await;
    mine.client.sync_once(Default::default()).await.unwrap();
    let there = mine.client.get_room(room.room_id()).unwrap();
    there.send_raw("m.poll.start", poll("Walk?")).await.unwrap();
    let own = |messages: &[Message]| {
        let own = messages.iter().rfind(|m| m.own && m.poll.is_some());
        own.map(|m| (m.id.clone(), m.poll.clone().unwrap()))
    };
    let (message_id, _) = expect_timeline(&anemo, "the user's poll", &id, own).await;
    anemo.handle.send(MessageCommand::EditPoll {
        conversation: id.clone(),
        message_id,
        poll: caelum_core::NewPoll {
            question: "Swim?".into(),
            answers: vec!["Rice".into(), "No".into()],
            max_selections: 1,
            disclosed: true,
        },
    });
    let changed = expect_timeline(&anemo, "the changed poll", &id, |messages| {
        own(messages)
            .map(|(_, poll)| poll)
            .filter(|p| p.question == "Swim?")
    })
    .await;
    let ids: Vec<&str> = changed.answers.iter().map(|a| a.id.as_str()).collect();
    assert_eq!(ids, ["rice", "1"]);
    anemo.stop().await;
}

/// A new device without the recovery key resets the user's encryption,
/// with the account password, and gets a new key that works on the next
/// device; the old one no longer does.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn what_the_server_missed_is_sent_once_it_is_back() {
    let hs = homeserver();
    let user = unique("user");
    register(&hs, &user).await;
    let away = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let gone = away.clone();
    let front = in_front_of(&hs, move |_, _| {
        gone.load(std::sync::atomic::Ordering::Relaxed)
            .then_some((502, "{}"))
    })
    .await;
    let anemo = Anemo::sign_in(&front, &user);
    // Without encryption, whose keys the SDK asks for until it gets them.
    anemo.handle.send(RoomCommand::CreateRoom {
        name: "Alone".into(),
        private: false,
        invite: Vec::new(),
        space: None,
    });
    let room = anemo
        .expect("the room", |e| match e {
            BackendEvent::Room(RoomEvent::ConversationReady(id)) => Some(id.clone()),
            _ => None,
        })
        .await;
    anemo
        .handle
        .send(ConversationCommand::OpenConversation(room.clone()));

    let say = |body: &str| MessageCommand::SendText {
        conversation: room.clone(),
        body: body.into(),
        reply_to: None,
        mentions: Vec::new(),
        thread: None,
        preview: None,
    };
    anemo.handle.send(say("hello"));
    sent(&anemo, &room, "hello").await;

    away.store(true, std::sync::atomic::Ordering::Relaxed);
    anemo.handle.send(say("anyone there?"));
    let state = async |state: MessageState| {
        expect_timeline(&anemo, &format!("{state:?}"), &room, |messages| {
            messages
                .iter()
                .any(|m| m.body == "anyone there?" && m.state == state)
                .then_some(())
        })
        .await
    };
    state(MessageState::Failed).await;
    away.store(false, std::sync::atomic::Ordering::Relaxed);
    state(MessageState::Sent).await;
    anemo.stop().await;
}
