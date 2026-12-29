// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! What notifies, with the app open and through push.

use std::time::Duration;

use caelum_core::{
    AccountCommand, AccountEvent, Alert, BackendCommand, BackendEvent, ConversationCommand,
    ConversationId, MessageCommand, NotifyAbout, NotifyDefaults, NotifyLevel, PushEndpoint,
    RoomCommand, RoomEvent, ThreadCommand, TimelineEvent,
};
use matrix_sdk::Client;
use matrix_sdk::ruma::api::client::room::create_room;
use matrix_sdk::ruma::events::Mentions;
use matrix_sdk::ruma::events::relation::Thread;
use matrix_sdk::ruma::events::room::message::{Relation, RoomMessageEventContent};
use tokio::sync::mpsc;

use crate::common::STEP;
use crate::support::{
    Anemo, OtherDevice, PASSWORD, expect_listed, expect_notification, homeserver, register, unique,
};

fn set_notify(anemo: &Anemo, room: &ConversationId, level: NotifyLevel) {
    anemo.handle.send(ConversationCommand::SetNotify {
        conversation: room.clone(),
        level,
    });
}

/// Bob finds Alice among the room's members and mentions her: with her
/// room set to mentions only, she is notified.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn members_are_found_and_mentioned() {
    let hs = homeserver();
    let alice = unique("alice");
    let bob = unique("bob");
    let carol = unique("carol");
    for user in [&alice, &bob, &carol] {
        register(&hs, user).await;
    }
    let carol_client = OtherDevice::sign_in(&hs, &carol).await.client;
    let server = carol_client.user_id().unwrap().server_name().to_owned();
    let alice_id = format!("@{alice}:{server}");
    let bob_id = format!("@{bob}:{server}");
    let alice_anemo = Anemo::sign_in(&hs, &alice);
    let bob_anemo = Anemo::sign_in(&hs, &bob);

    let mut create = create_room::v3::Request::new();
    create.name = Some("Plans".into());
    create.invite = vec![
        alice_id.as_str().try_into().unwrap(),
        bob_id.as_str().try_into().unwrap(),
    ];
    let plans = carol_client.create_room(create).await.unwrap();
    let plans_id = ConversationId(plans.room_id().to_string());
    for anemo in [&alice_anemo, &bob_anemo] {
        expect_listed(
            anemo,
            "the invitation",
            &plans_id,
            Some(&|c| c.invite.is_some()),
        )
        .await;
        anemo.handle.send(ConversationCommand::AnswerInvite {
            conversation: plans_id.clone(),
            accept: true,
        });
        expect_listed(anemo, "joined", &plans_id, Some(&|c| c.invite.is_none())).await;
    }
    set_notify(&alice_anemo, &plans_id, NotifyLevel::Mentions);
    expect_listed(
        &alice_anemo,
        "mentions only",
        &plans_id,
        Some(&|c| c.notify == NotifyLevel::Mentions),
    )
    .await;

    // Bob types "@" and the start of Alice's name.
    bob_anemo
        .handle
        .send(ConversationCommand::OpenConversation(plans_id.clone()));
    let query = alice[..3].to_owned();
    bob_anemo.handle.send(RoomCommand::FindMembers {
        conversation: plans_id.clone(),
        query: query.clone(),
    });
    let found = bob_anemo
        .expect("members found", |e| match e {
            BackendEvent::Room(RoomEvent::MemberMatches {
                conversation,
                query: q,
                members,
            }) if *conversation == plans_id && *q == query => Some(members.clone()),
            _ => None,
        })
        .await;
    let member = found
        .iter()
        .find(|m| m.id == alice_id)
        .unwrap_or_else(|| panic!("Alice among {found:?}"))
        .clone();
    assert!(found.iter().all(|m| m.id != bob_id), "{found:?}");

    let says = |body: String, mentions: Vec<caelum_core::Member>| {
        bob_anemo.handle.send(MessageCommand::SendText {
            conversation: plans_id.clone(),
            body,
            reply_to: None,
            mentions,
            thread: None,
            preview: None,
        })
    };
    says("Anyone?".into(), Vec::new());
    says(
        format!("{} are you coming?", member.name),
        vec![member.clone()],
    );
    let n = expect_notification(&alice_anemo, "the mention", &plans_id, Some("Anyone?")).await;
    assert!(n.mention, "{n:?}");
    assert!(n.text.contains("are you coming?"), "{n:?}");

    alice_anemo.stop().await;
    bob_anemo.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn notifications_follow_push_rules() {
    let hs = homeserver();
    let alice = unique("alice");
    let bob = unique("bob");
    let carol = unique("carol");
    for user in [&alice, &bob, &carol] {
        register(&hs, user).await;
    }
    let carol_client = OtherDevice::sign_in(&hs, &carol).await.client;
    let server = carol_client.user_id().unwrap().server_name().to_owned();
    let alice_id = format!("@{alice}:{server}");
    let alice_anemo = Anemo::sign_in(&hs, &alice);
    let bob_anemo = Anemo::sign_in(&hs, &bob);

    // Carol has a picture.
    let picture = include_bytes!("../../../caelum-image/tests/images/two.png");
    carol_client
        .account()
        .upload_avatar(&mime::IMAGE_PNG, picture.to_vec())
        .await
        .unwrap();

    // Carol's invitation notifies Alice.
    let mut create = create_room::v3::Request::new();
    create.name = Some("Plans".into());
    create.invite = vec![alice_id.as_str().try_into().unwrap()];
    let plans = carol_client.create_room(create).await.unwrap();
    let plans_id = ConversationId(plans.room_id().to_string());
    let n = expect_notification(&alice_anemo, "the invitation", &plans_id, None).await;
    assert!(!n.actionable);
    assert!(n.text.contains("invited you"), "{n:?}");
    alice_anemo.handle.send(ConversationCommand::AnswerInvite {
        conversation: plans_id.clone(),
        accept: true,
    });
    expect_listed(
        &alice_anemo,
        "the joined room",
        &plans_id,
        Some(&|c| c.invite.is_none()),
    )
    .await;

    // A group message notifies her under the room's name, from Carol.
    let say = |content: RoomMessageEventContent| {
        let plans = plans.clone();
        async move { plans.send(content).await.unwrap() }
    };
    say(RoomMessageEventContent::text_plain("Who is coming?")).await;
    let n = expect_notification(&alice_anemo, "Carol's message", &plans_id, None).await;
    assert_eq!(n.title, "Plans");
    assert_eq!(n.sender.as_deref(), Some(carol.as_str()), "{n:?}");
    assert_eq!((n.text.as_str(), n.mention), ("Who is coming?", false));
    assert!(n.avatar.is_some_and(|key| key.starts_with("mxc://")));
    assert!(n.picture.is_some_and(|b| b.starts_with(b"\x89PNG")));

    // With Mentions, only the message mentioning her does. Synapse's push
    // rules count only intentional mentions (`m.mentions`), not her name in
    // the text.
    set_notify(&alice_anemo, &plans_id, NotifyLevel::Mentions);
    expect_listed(
        &alice_anemo,
        "mentions only",
        &plans_id,
        Some(&|c| c.notify == NotifyLevel::Mentions),
    )
    .await;
    say(RoomMessageEventContent::text_plain("Anyone?")).await;
    let mention =
        RoomMessageEventContent::text_plain(format!("{alice}, are you coming?")).add_mentions(
            Mentions::with_user_ids([alice_id.as_str().try_into().unwrap()]),
        );
    say(mention).await;
    let n = expect_notification(&alice_anemo, "the mention", &plans_id, Some("Anyone?")).await;
    assert!(n.mention, "{n:?}");

    // Bob's encrypted direct messages notify her with his name alone.
    bob_anemo
        .handle
        .send(AccountCommand::AddContact(alice_id.clone()));
    let dm = bob_anemo
        .expect("the new chat", |e| match e {
            BackendEvent::Room(RoomEvent::ConversationReady(id)) => Some(id.clone()),
            _ => None,
        })
        .await;
    expect_notification(&alice_anemo, "the chat invitation", &dm, None).await;
    alice_anemo.handle.send(ConversationCommand::AnswerInvite {
        conversation: dm.clone(),
        accept: true,
    });
    alice_anemo
        .expect("joined", |e| match e {
            BackendEvent::Room(RoomEvent::ConversationReady(id)) if *id == dm => Some(()),
            _ => None,
        })
        .await;
    alice_anemo
        .handle
        .send(ConversationCommand::OpenConversation(dm.clone()));
    let bob_says = |body: &str| {
        bob_anemo.handle.send(MessageCommand::SendText {
            conversation: dm.clone(),
            body: body.into(),
            reply_to: None,
            mentions: Vec::new(),
            thread: None,
            preview: None,
        })
    };
    bob_says("Lunch?");
    let n = expect_notification(&alice_anemo, "Bob's message", &dm, None).await;
    assert_eq!(n.title, bob);
    assert_eq!((n.sender.as_deref(), n.text.as_str()), (None, "Lunch?"));

    // Off silences the chat, and Default brings it back.
    set_notify(&alice_anemo, &dm, NotifyLevel::Off);
    expect_listed(
        &alice_anemo,
        "notifications off",
        &dm,
        Some(&|c| c.notify == NotifyLevel::Off),
    )
    .await;
    bob_says("Pizza?");
    alice_anemo
        .expect("the silenced message", |e| match e {
            BackendEvent::Notify(n) => panic!("notified of {n:?}"),
            BackendEvent::Timeline(TimelineEvent::TimelineReset {
                conversation,
                messages,
            }) if *conversation == dm => messages.iter().any(|m| m.body == "Pizza?").then_some(()),
            _ => None,
        })
        .await;
    set_notify(&alice_anemo, &dm, NotifyLevel::Default);
    expect_listed(
        &alice_anemo,
        "notifications back",
        &dm,
        Some(&|c| c.notify == NotifyLevel::Default),
    )
    .await;
    bob_says("Pasta?");
    let n = expect_notification(&alice_anemo, "the next message", &dm, Some("Pizza?")).await;
    assert_eq!(n.text, "Pasta?");

    // The invitation notified once, even if it synced again; another one
    // after Alice was removed is a new one.
    let alice_user = <&matrix_sdk::ruma::UserId>::try_from(alice_id.as_str()).unwrap();
    plans.kick_user(alice_user, None).await.unwrap();
    expect_listed(&alice_anemo, "Alice removed", &plans_id, None).await;
    plans.invite_user_by_id(alice_user).await.unwrap();
    let n = expect_notification(&alice_anemo, "the new invitation", &plans_id, None).await;
    assert!(n.text.contains("invited you"), "{n:?}");

    alice_anemo.stop().await;
    bob_anemo.stop().await;
}

/// With rooms set to mentions only for the whole account, a keyword still
/// notifies, until it is removed.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn account_defaults_and_keywords_decide_what_notifies() {
    let hs = homeserver();
    let alice = unique("alice");
    let carol = unique("carol");
    register(&hs, &alice).await;
    register(&hs, &carol).await;
    let carol_client = OtherDevice::sign_in(&hs, &carol).await.client;
    let server = carol_client.user_id().unwrap().server_name().to_owned();
    let alice_id = format!("@{alice}:{server}");
    let anemo = Anemo::sign_in(&hs, &alice);
    let defaults = async |what: &str, want: &dyn Fn(&NotifyDefaults) -> bool| {
        anemo
            .expect(what, |e| match e {
                BackendEvent::Account(AccountEvent::NotifyDefaults(d)) => want(d).then_some(()),
                _ => None,
            })
            .await
    };
    defaults("the server's defaults", &|d| {
        d.direct == Some(NotifyLevel::All) && d.groups == Some(NotifyLevel::All)
    })
    .await;
    anemo.handle.send(AccountCommand::SetNotifyDefault {
        direct: false,
        level: NotifyLevel::Mentions,
    });
    defaults("rooms on mentions only", &|d| {
        d.direct == Some(NotifyLevel::All) && d.groups == Some(NotifyLevel::Mentions)
    })
    .await;
    let keyword = |on| {
        anemo.handle.send(AccountCommand::SetKeyword {
            keyword: "sea anemone".into(),
            on,
        })
    };
    keyword(true);
    defaults("the keyword", &|d| d.keywords == ["sea anemone"]).await;

    let mut create = create_room::v3::Request::new();
    create.name = Some("Tide pool".into());
    create.invite = vec![alice_id.as_str().try_into().unwrap()];
    let room = carol_client.create_room(create).await.unwrap();
    let id = ConversationId(room.room_id().to_string());
    // A room of two takes the rules for one-to-one chats: Bob makes three.
    let bob = unique("bob");
    register(&hs, &bob).await;
    let bob_client = OtherDevice::sign_in(&hs, &bob).await.client;
    room.invite_user_by_id(bob_client.user_id().unwrap())
        .await
        .unwrap();
    bob_client.join_room_by_id(room.room_id()).await.unwrap();
    expect_notification(&anemo, "the invitation", &id, None).await;
    anemo.handle.send(ConversationCommand::AnswerInvite {
        conversation: id.clone(),
        accept: true,
    });
    expect_listed(&anemo, "joined", &id, Some(&|c| c.invite.is_none())).await;
    let say = async |body: &str| {
        room.send(RoomMessageEventContent::text_plain(body))
            .await
            .unwrap();
    };
    say("Low tide at noon").await;
    say("Look, a sea anemone!").await;
    let n = expect_notification(&anemo, "the keyword", &id, Some("Low tide at noon")).await;
    assert_eq!(n.text, "Look, a sea anemone!");

    keyword(false);
    defaults("no keyword", &|d| d.keywords.is_empty()).await;
    anemo.handle.send(AccountCommand::SetNotifyDefault {
        direct: false,
        level: NotifyLevel::All,
    });
    defaults("rooms on all messages", &|d| {
        d.groups == Some(NotifyLevel::All)
    })
    .await;
    say("Another sea anemone").await;
    let n = expect_notification(&anemo, "any message", &id, None).await;
    assert_eq!(n.text, "Another sea anemone");

    // How they notify is changed by itself.
    for on in [true, false] {
        let alert = Alert {
            on: true,
            sound: on,
            highlight: on,
        };
        let about = NotifyAbout::Groups;
        anemo.handle.send(AccountCommand::SetAlert { about, alert });
        defaults("rooms with or without a sound", &|d| {
            d.alerts.contains(&(about, alert))
        })
        .await;
        say("And one more").await;
        let n = expect_notification(&anemo, "a message", &id, None).await;
        assert_eq!((n.sound, n.mention), (on, on));
    }

    // Carol's messages notify only where they mention someone, Bob's all do.
    let carol_id = carol_client.user_id().unwrap().to_string();
    let bob_id = bob_client.user_id().unwrap().to_string();
    let person = |user: &str, level| {
        let user = user.to_owned();
        anemo
            .handle
            .send(AccountCommand::SetPersonLevel { user, level })
    };
    let bobs = bob_client.get_room(room.room_id()).unwrap();
    let bob_says = async |content: RoomMessageEventContent| {
        bobs.send(content).await.unwrap();
    };
    person(&carol_id, NotifyLevel::Mentions);
    defaults("a rule for Carol", &|d| {
        d.people == [(carol_id.clone(), NotifyLevel::Mentions)]
    })
    .await;
    say("Quiet from Carol").await;
    bob_says(RoomMessageEventContent::text_plain("Hello from Bob")).await;
    let n = expect_notification(&anemo, "Bob's message", &id, Some("Quiet from Carol")).await;
    assert_eq!(n.text, "Hello from Bob");
    // With the room's default on mentions only, one person can still be heard.
    anemo.handle.send(AccountCommand::SetNotifyDefault {
        direct: false,
        level: NotifyLevel::Mentions,
    });
    person(&carol_id, NotifyLevel::All);
    defaults("Carol heard, others not", &|d| {
        d.groups == Some(NotifyLevel::Mentions)
            && d.people == [(carol_id.clone(), NotifyLevel::All)]
    })
    .await;
    bob_says(RoomMessageEventContent::text_plain("Quiet from Bob")).await;
    say("Hello from Carol").await;
    let n = expect_notification(&anemo, "Carol's message", &id, Some("Quiet from Bob")).await;
    assert_eq!(n.text, "Hello from Carol");
    assert!(n.sound);
    person(&carol_id, NotifyLevel::Default);
    person(&bob_id, NotifyLevel::All);
    defaults("the rule of Carol gone", &|d| {
        d.people == [(bob_id.clone(), NotifyLevel::All)]
    })
    .await;

    // Bots stay quiet until they are let notify.
    let about = NotifyAbout::Bot;
    let bots = |on| Alert {
        on,
        sound: false,
        highlight: false,
    };
    bob_says(RoomMessageEventContent::notice_plain("Quiet from a bot")).await;
    bob_says(RoomMessageEventContent::text_plain("By hand")).await;
    let n = expect_notification(&anemo, "Bob himself", &id, Some("Quiet from a bot")).await;
    assert_eq!(n.text, "By hand");
    let alert = bots(true);
    anemo.handle.send(AccountCommand::SetAlert { about, alert });
    defaults("bots let through", &|d| d.alerts.contains(&(about, alert))).await;
    bob_says(RoomMessageEventContent::notice_plain("Hello from a bot")).await;
    let n = expect_notification(&anemo, "the bot", &id, None).await;
    assert_eq!(n.text, "Hello from a bot");
    person(&bob_id, NotifyLevel::Default);

    // Mentions are turned off, and on again as they were.
    let mention = async |body: &str| {
        let user = alice_id.as_str().try_into().unwrap();
        let content = RoomMessageEventContent::text_plain(body);
        bob_says(content.add_mentions(Mentions::with_user_ids([user]))).await;
    };
    let about = NotifyAbout::Mention;
    let alert = |on| Alert {
        on,
        sound: true,
        highlight: true,
    };
    for (on, body) in [(false, "Quiet mention"), (true, "Loud mention")] {
        let alert = alert(on);
        anemo.handle.send(AccountCommand::SetAlert { about, alert });
        defaults("mentions on or off", &|d| {
            d.alerts.contains(&(about, alert)) && d.people.is_empty()
        })
        .await;
        mention(body).await;
        // It is judged by the rules of when it came in, so they stay as they
        // are until it has.
        let (mut told, mut listed) = (false, false);
        anemo
            .expect(body, |e| {
                match e {
                    BackendEvent::Notify(n) => {
                        assert!(on && n.text == body && n.mention && n.sound, "{n:?}");
                        told = true;
                    }
                    BackendEvent::Room(RoomEvent::ConversationsReset(list)) => {
                        let mut lines = list.iter().filter_map(|c| c.last_message.as_deref());
                        listed |= lines.any(|line| line.ends_with(body));
                    }
                    _ => {}
                }
                (listed && told == on).then_some(())
            })
            .await;
    }

    // A rule of another app is turned off and removed.
    use matrix_sdk::ruma::api::client::push::set_pushrule;
    use matrix_sdk::ruma::push::{NewConditionalPushRule, NewPushRule};
    let other = OtherDevice::sign_in(&hs, &alice).await.client;
    let rule = NewConditionalPushRule::new("no stickers".into(), Vec::new(), Vec::new());
    other
        .send(set_pushrule::v3::Request::new(NewPushRule::Override(rule)))
        .await
        .unwrap();
    let rule = "override/no stickers";
    let change = |on| {
        anemo.handle.send(AccountCommand::ChangeRule {
            id: rule.into(),
            on,
        })
    };
    defaults("the rule", &|d| {
        d.others.iter().any(|r| r.id == rule && r.on)
    })
    .await;
    change(Some(false));
    defaults("the rule off", &|d| {
        d.others.iter().any(|r| r.id == rule && !r.on)
    })
    .await;
    change(None);
    defaults("no rule", &|d| d.others.is_empty()).await;
    anemo.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn nothing_notifies_with_all_notifications_off() {
    let hs = homeserver();
    let alice = unique("alice");
    let bob = unique("bob");
    register(&hs, &alice).await;
    register(&hs, &bob).await;
    let bob_client = OtherDevice::sign_in(&hs, &bob).await.client;
    let alice_id = format!("@{alice}:{}", bob_client.user_id().unwrap().server_name());
    let anemo = Anemo::sign_in(&hs, &alice);
    let set = async |off: bool| {
        anemo
            .handle
            .send(AccountCommand::SetAllNotificationsOff(off));
        anemo
            .expect("the switch", |e| match e {
                BackendEvent::Account(AccountEvent::NotifyDefaults(d)) => {
                    (d.all_off == off).then_some(())
                }
                _ => None,
            })
            .await
    };
    let mut create = create_room::v3::Request::new();
    create.invite = vec![alice_id.as_str().try_into().unwrap()];
    let room = bob_client.create_room(create).await.unwrap();
    let id = ConversationId(room.room_id().to_string());
    expect_notification(&anemo, "the invitation", &id, None).await;
    anemo.handle.send(ConversationCommand::AnswerInvite {
        conversation: id.clone(),
        accept: true,
    });
    expect_listed(&anemo, "joined", &id, Some(&|c| c.invite.is_none())).await;
    let say = async |body: &str| {
        room.send(RoomMessageEventContent::text_plain(body))
            .await
            .unwrap();
    };
    set(true).await;
    say("Quiet").await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    set(false).await;
    say("Loud").await;
    let n = expect_notification(&anemo, "the next message", &id, None).await;
    assert_eq!(n.text, "Loud");
    anemo.stop().await;
}

/// A server that knows about following threads: replies in one the user
/// does not follow stay quiet, and writing in it follows it.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER with msc4306_enabled"]
async fn followed_threads_notify() {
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
    let root = room
        .send(RoomMessageEventContent::text_plain("a topic"))
        .await
        .unwrap()
        .response
        .event_id;
    let reply = async |body: &str| {
        let mut content = RoomMessageEventContent::text_plain(body);
        content.relates_to = Some(Relation::Thread(Thread::plain(root.clone(), root.clone())));
        room.send(content).await.unwrap();
    };
    let followed = async |what: &str, want: bool| {
        anemo
            .expect(what, |e| match e {
                BackendEvent::Timeline(TimelineEvent::ThreadFollowed {
                    conversation,
                    followed,
                    ..
                }) if *conversation == id => (*followed == want).then_some(()),
                _ => None,
            })
            .await
    };
    reply("nobody asked").await;
    room.send(RoomMessageEventContent::text_plain("back to the room"))
        .await
        .unwrap();
    // The topic itself may still notify.
    let quiet = async |what: &str, unheard: &str, text: &str| {
        anemo
            .expect(what, |e| match e {
                BackendEvent::Notify(n) => {
                    assert_ne!(n.text, unheard, "{n:?}");
                    (n.text == text).then_some(())
                }
                _ => None,
            })
            .await
    };
    quiet(
        "only the room's message",
        "nobody asked",
        "back to the room",
    )
    .await;

    anemo.handle.send(ThreadCommand::OpenThread {
        conversation: id.clone(),
        root: root.to_string(),
    });
    followed("not followed", false).await;
    let follow = |follow| {
        anemo.handle.send(ThreadCommand::FollowThread {
            conversation: id.clone(),
            root: root.to_string(),
            follow,
        })
    };
    follow(true);
    followed("followed", true).await;
    reply("you asked for it").await;
    quiet("a reply", "", "you asked for it").await;
    follow(false);
    followed("no longer followed", false).await;
    reply("quiet again").await;
    room.send(RoomMessageEventContent::text_plain("the room again"))
        .await
        .unwrap();
    quiet("only the room", "quiet again", "the room again").await;

    // Writing in it follows it.
    anemo.handle.send(MessageCommand::SendText {
        conversation: id.clone(),
        body: "let me add".into(),
        reply_to: None,
        mentions: Vec::new(),
        thread: Some(root.to_string()),
        preview: None,
    });
    followed("followed by writing", true).await;
    reply("thanks").await;
    quiet("the answer", "", "thanks").await;
    anemo.stop().await;
}

/// A Matrix push gateway on this machine, as a UnifiedPush server has: it
/// answers discovery and hands over the pushes the homeserver sends it.
async fn push_gateway() -> (String, mpsc::UnboundedReceiver<serde_json::Value>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (tx, pushes) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            tokio::spawn(serve_gateway(stream, tx.clone()));
        }
    });
    (base, pushes)
}

async fn serve_gateway(
    stream: tokio::net::TcpStream,
    pushes: mpsc::UnboundedSender<serde_json::Value>,
) {
    use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _};
    let mut stream = tokio::io::BufReader::new(stream);
    loop {
        let mut request = String::new();
        if stream.read_line(&mut request).await.unwrap_or(0) == 0 {
            return;
        }
        let mut length = 0;
        loop {
            let mut line = String::new();
            if stream.read_line(&mut line).await.unwrap_or(0) == 0 {
                return;
            }
            let line = line.trim_end();
            if line.is_empty() {
                break;
            }
            if let Some((name, value)) = line.split_once(':')
                && name.eq_ignore_ascii_case("content-length")
            {
                length = value.trim().parse().unwrap();
            }
        }
        let mut body = vec![0; length];
        stream.read_exact(&mut body).await.unwrap();
        let answer = if request.starts_with("POST") {
            let _ = pushes.send(serde_json::from_slice(&body).unwrap());
            r#"{"rejected":[]}"#
        } else {
            r#"{"unifiedpush":{"gateway":"matrix"}}"#
        };
        let response = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{answer}",
            answer.len()
        );
        stream
            .get_mut()
            .write_all(response.as_bytes())
            .await
            .unwrap();
    }
}

/// Waits until the user's pushers include one for `endpoint` (or, with
/// `None`, none of Anemo's), and returns it.
async fn expect_pusher(client: &Client, endpoint: Option<&str>) -> Option<serde_json::Value> {
    use matrix_sdk::ruma::api::client::push::get_pushers;
    tokio::time::timeout(STEP, async {
        loop {
            let pushers = client
                .send(get_pushers::v3::Request::new())
                .await
                .unwrap()
                .pushers;
            let ours = pushers
                .iter()
                .find(|p| p.ids.app_id == "im.caelum.anemo")
                .map(|p| serde_json::to_value(p).unwrap());
            match (endpoint, ours) {
                (Some(endpoint), Some(p)) if p["pushkey"] == endpoint => return Some(p),
                (None, None) => return None,
                _ => tokio::time::sleep(Duration::from_millis(300)).await,
            }
        }
    })
    .await
    .expect("the pusher")
}

/// A browser's pusher names its gateway and carries the keys to encrypt
/// pushes with, which the homeserver hands to the gateway each time.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn a_browsers_pusher_carries_its_keys() {
    let hs = homeserver();
    let (alice, bob) = (unique("alice"), unique("bob"));
    for user in [&alice, &bob] {
        register(&hs, user).await;
    }
    let (gateway, mut pushes) = push_gateway().await;
    let alice_anemo = Anemo::sign_in(&hs, &alice);
    let alice_other = Client::builder().homeserver_url(&hs).build().await.unwrap();
    alice_other
        .matrix_auth()
        .login_username(&alice, PASSWORD)
        .await
        .unwrap();
    let endpoint = |name: &str| PushEndpoint {
        url: format!("https://push.example.org/{name}"),
        keys: Some(caelum_core::PushKeys {
            p256dh: format!("public-{name}"),
            auth: format!("auth-{name}"),
        }),
        gateway: Some(format!("{gateway}/_matrix/push/v1/notify")),
    };
    let set = |endpoint| {
        let command = BackendCommand::SetPush(endpoint);
        alice_anemo.handle.send(command);
    };
    set(Some(endpoint("one")));
    expect_pusher(&alice_other, Some("public-one")).await;
    // Subscribed anew, the earlier pusher goes.
    set(Some(endpoint("two")));
    let pusher = expect_pusher(&alice_other, Some("public-two")).await;
    let data = &pusher.unwrap()["data"];
    assert_eq!(data["endpoint"], "https://push.example.org/two");
    assert_eq!(data["auth"], "auth-two");
    assert_eq!(data["format"], "event_id_only");

    // The gateway gets them with each push.
    let bob_anemo = Anemo::sign_in(&hs, &bob);
    bob_anemo.handle.send(RoomCommand::CreateRoom {
        name: "Browsers".into(),
        private: true,
        invite: vec![alice_other.user_id().unwrap().to_string()],
        space: None,
    });
    let push = tokio::time::timeout(STEP, pushes.recv())
        .await
        .expect("a push for the invitation")
        .unwrap();
    let device = &push["notification"]["devices"][0];
    assert_eq!(device["pushkey"], "public-two", "{push}");
    assert_eq!(device["data"]["endpoint"], data["endpoint"], "{push}");
    assert_eq!(device["data"]["auth"], data["auth"], "{push}");

    set(None);
    expect_pusher(&alice_other, None).await;
    alice_anemo.stop().await;
    bob_anemo.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn pushes_name_what_notified_while_away() {
    let hs = homeserver();
    let alice = unique("alice");
    let bob = unique("bob");
    for user in [&alice, &bob] {
        register(&hs, user).await;
    }
    let (gateway, mut pushes) = push_gateway().await;
    // The endpoint's host has its own gateway, which discovery finds.
    let endpoint = format!("{gateway}/up/{alice}?up=1");
    let alice_anemo = Anemo::sign_in(&hs, &alice);
    let bob_anemo = Anemo::sign_in(&hs, &bob);
    alice_anemo
        .handle
        .send(BackendCommand::SetPush(Some(PushEndpoint {
            url: endpoint.clone(),
            keys: None,
            gateway: None,
        })));
    // Another of Alice's devices lists her pushers.
    let alice_other = Client::builder().homeserver_url(&hs).build().await.unwrap();
    alice_other
        .matrix_auth()
        .login_username(&alice, PASSWORD)
        .await
        .unwrap();
    let alice_id = alice_other.user_id().unwrap().to_string();
    let pusher = expect_pusher(&alice_other, Some(&endpoint)).await.unwrap();
    assert_eq!(pusher["kind"], "http", "{pusher}");
    assert_eq!(
        pusher["data"]["url"],
        format!("{gateway}/_matrix/push/v1/notify"),
        "{pusher}"
    );
    assert_eq!(pusher["data"]["format"], "event_id_only", "{pusher}");

    // Bob makes a private, encrypted room for Alice, and she joins.
    bob_anemo.handle.send(RoomCommand::CreateRoom {
        name: "Night owls".into(),
        private: true,
        invite: vec![alice_id],
        space: None,
    });
    let room = bob_anemo
        .expect("the new room", |e| match e {
            BackendEvent::Room(RoomEvent::ConversationReady(id)) => Some(id.clone()),
            _ => None,
        })
        .await;
    expect_listed(
        &alice_anemo,
        "the invitation",
        &room,
        Some(&|c| c.invite.is_some()),
    )
    .await;
    alice_anemo.handle.send(ConversationCommand::AnswerInvite {
        conversation: room.clone(),
        accept: true,
    });
    expect_listed(&alice_anemo, "joined", &room, Some(&|c| c.invite.is_none())).await;

    // Alice's app is closed when Bob writes; her server pushes.
    let (alice_dir, alice_account) = alice_anemo.stop_keeping_data().await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    while pushes.try_recv().is_ok() {}
    bob_anemo.handle.send(MessageCommand::SendText {
        conversation: room.clone(),
        body: "Are you awake?".into(),
        reply_to: None,
        mentions: Vec::new(),
        thread: None,
        preview: None,
    });
    let push = tokio::time::timeout(STEP, async {
        loop {
            let push = pushes.recv().await.unwrap();
            if push["notification"]["room_id"] == room.0.as_str()
                && push["notification"]["event_id"].is_string()
            {
                return push;
            }
        }
    })
    .await
    .expect("the push");
    let notification = &push["notification"];
    assert_eq!(notification["devices"][0]["pushkey"], endpoint, "{push}");
    // Only the IDs: nothing of the message reaches the gateway.
    for field in ["content", "sender", "type", "room_name"] {
        assert!(notification.get(field).is_none(), "{field} in {push}");
    }

    // The push wakes the app long after the message, too late for the
    // sync to notify it: only the push can.
    tokio::time::sleep(Duration::from_secs(62)).await;
    let alice_anemo = Anemo::restore(alice_dir, alice_account);
    alice_anemo
        .handle
        .send(BackendCommand::Pushed(serde_json::to_vec(&push).unwrap()));
    let notified = expect_notification(&alice_anemo, "the pushed message", &room, None).await;
    assert_eq!(notified.text, "Are you awake?");
    assert_eq!(notified.title, "Night owls");
    assert_eq!(notified.sender.as_deref(), Some(bob.as_str()));

    // Push stops when asked.
    alice_anemo.handle.send(BackendCommand::SetPush(None));
    assert_eq!(expect_pusher(&alice_other, None).await, None);
    alice_anemo.stop().await;
    bob_anemo.stop().await;
}

/// Without the pushes for them, as when they expired while the phone was
/// off, messages from meanwhile notify once a session starts for that.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn messages_from_while_away_notify_without_their_push() {
    use matrix_sdk::ruma::api::client::receipt::create_receipt::v3::ReceiptType;
    use matrix_sdk::ruma::events::receipt::ReceiptThread;
    use matrix_sdk::ruma::events::room::message::RoomMessageEventContent;

    let hs = homeserver();
    let alice = unique("alice");
    let bob = unique("bob");
    for user in [&alice, &bob] {
        register(&hs, user).await;
    }
    let alice_anemo = Anemo::sign_in(&hs, &alice);
    let bob_anemo = Anemo::sign_in(&hs, &bob);
    let alice_other = Client::builder().homeserver_url(&hs).build().await.unwrap();
    alice_other
        .matrix_auth()
        .login_username(&alice, PASSWORD)
        .await
        .unwrap();
    let alice_id = alice_other.user_id().unwrap().to_string();
    let mut rooms = Vec::new();
    for (name, private) in [("Night owls", true), ("Early birds", false)] {
        bob_anemo.handle.send(RoomCommand::CreateRoom {
            name: name.into(),
            private,
            invite: vec![alice_id.clone()],
            space: None,
        });
        let room = bob_anemo.ready("the new room").await;
        expect_listed(
            &alice_anemo,
            "the invitation",
            &room,
            Some(&|c| c.invite.is_some()),
        )
        .await;
        alice_anemo.handle.send(ConversationCommand::AnswerInvite {
            conversation: room.clone(),
            accept: true,
        });
        expect_listed(&alice_anemo, "joined", &room, Some(&|c| c.invite.is_none())).await;
        // The default for a larger room is mentions only on some servers.
        alice_anemo.handle.send(ConversationCommand::SetNotify {
            conversation: room.clone(),
            level: NotifyLevel::All,
        });
        rooms.push(room);
    }
    let [owls, birds] = &rooms[..] else {
        unreachable!()
    };
    tokio::time::sleep(Duration::from_secs(3)).await;

    let (alice_dir, alice_account) = alice_anemo.stop_keeping_data().await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let say = |room: &ConversationId, body: &str| MessageCommand::SendText {
        conversation: room.clone(),
        body: body.into(),
        reply_to: None,
        mentions: Vec::new(),
        thread: None,
        preview: None,
    };
    bob_anemo.handle.send(say(owls, "Are you awake?"));
    bob_anemo.handle.send(say(owls, "Never mind."));
    bob_anemo.handle.send(say(birds, "Good morning"));
    // She reads the other room elsewhere.
    alice_other.sync_once(Default::default()).await.unwrap();
    let id = matrix_sdk::ruma::RoomId::parse(&birds.0).unwrap();
    let read = tokio::time::timeout(STEP, async {
        loop {
            let options = matrix_sdk::room::MessagesOptions::backward();
            let page = alice_other.get_room(&id).unwrap().messages(options).await;
            let page = page.unwrap();
            let last = page.chunk.iter().find(|event| {
                let raw = event.raw();
                raw.get_field::<RoomMessageEventContent>("content")
                    .is_ok_and(|c| c.is_some_and(|c| c.body() == "Good morning"))
            });
            if let Some(last) = last {
                return last.event_id().unwrap().to_owned();
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    })
    .await
    .unwrap();
    alice_other
        .get_room(&id)
        .unwrap()
        .send_single_receipt(ReceiptType::Read, ReceiptThread::Unthreaded, read)
        .await
        .unwrap();

    // Too late for the sync to notify them.
    tokio::time::sleep(Duration::from_secs(62)).await;
    let alice_anemo = Anemo::restore(alice_dir, alice_account);
    alice_anemo.handle.send(BackendCommand::Pushed(Vec::new()));
    let mut said = Vec::new();
    while let Ok(event) =
        tokio::time::timeout(Duration::from_secs(15), alice_anemo.events.recv()).await
    {
        if let (_, BackendEvent::Notify(notification)) = event.unwrap() {
            said.push((notification.title, notification.text));
        }
    }
    let owls = |text: &str| ("Night owls".to_owned(), text.to_owned());
    assert_eq!(said, [owls("Are you awake?"), owls("Never mind.")]);
    alice_anemo.stop().await;
    bob_anemo.stop().await;
}
