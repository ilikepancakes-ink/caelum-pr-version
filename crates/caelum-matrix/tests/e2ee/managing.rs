// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Making and managing rooms.

use caelum_core::{
    AccountCommand, AccountEvent, BackendEvent, ConversationCommand, ConversationId,
    EncryptionCommand, MessageCommand, MessageKind, RoomCommand, RoomEvent,
};
use matrix_sdk::ruma::api::client::room::create_room;

use crate::support::{
    Anemo, OtherDevice, expect_details, expect_listed, expect_timeline, homeserver, hs_name,
    register, room_settings, unique,
};

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn creating_and_managing_group_rooms() {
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

    // Alice creates a private room for Bob: encrypted, and hers to change.
    alice_anemo.handle.send(RoomCommand::CreateRoom {
        name: "Garden club".into(),
        private: true,
        invite: vec![bob_id.clone()],
        space: None,
    });
    let room = alice_anemo
        .expect("the new room", |e| match e {
            BackendEvent::Room(RoomEvent::ConversationReady(id)) => Some(id.clone()),
            _ => None,
        })
        .await;
    expect_listed(
        &alice_anemo,
        "the room listed",
        &room,
        Some(&|c| {
            c.name == "Garden club" && c.encrypted && c.kind == caelum_core::ConversationKind::Group
        }),
    )
    .await;
    alice_anemo
        .handle
        .send(ConversationCommand::OpenConversation(room.clone()));
    expect_details(&alice_anemo, "Alice's rights", &room, |d| {
        d.can_rename && d.can_set_topic && d.can_invite && !d.can_remove
    })
    .await;

    // Bob joins; he may invite people, as in any private room, but not
    // change it.
    expect_listed(
        &bob_anemo,
        "the invitation",
        &room,
        Some(&|c| c.invite.is_some()),
    )
    .await;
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
    bob_anemo
        .handle
        .send(ConversationCommand::OpenConversation(room.clone()));
    expect_details(&bob_anemo, "Bob's rights", &room, |d| {
        !d.can_rename && !d.can_set_topic && d.can_invite
    })
    .await;

    // Alice gives it a topic and a new name, which Bob sees.
    alice_anemo.handle.send(RoomCommand::SetTopic {
        conversation: room.clone(),
        topic: "Tomatoes and **beans**".into(),
    });
    expect_details(&bob_anemo, "the topic", &room, |d| {
        let formatted = d.formatted_topic.as_ref().map(|topic| topic.words());
        d.topic.as_deref() == Some("Tomatoes and **beans**")
            && formatted.as_deref() == Some("Tomatoes and beans")
    })
    .await;
    alice_anemo.handle.send(RoomCommand::Rename {
        conversation: room.clone(),
        name: "Allotment".into(),
    });
    expect_listed(
        &bob_anemo,
        "the new name",
        &room,
        Some(&|c| c.name == "Allotment"),
    )
    .await;

    // Alice invites Carol.
    alice_anemo.handle.send(RoomCommand::Invite {
        conversation: room.clone(),
        address: carol_id.clone(),
        reason: None,
    });
    expect_listed(
        &carol_anemo,
        "Carol's invitation",
        &room,
        Some(&|c| c.invite.is_some() && c.name == "Allotment"),
    )
    .await;

    // A public room is not encrypted, and Carol joins it by its ID.
    alice_anemo.handle.send(RoomCommand::CreateRoom {
        name: "Open garden".into(),
        private: false,
        invite: vec![],
        space: None,
    });
    let open = alice_anemo
        .expect("the public room", |e| match e {
            BackendEvent::Room(RoomEvent::ConversationReady(id)) => Some(id.clone()),
            _ => None,
        })
        .await;
    expect_listed(
        &alice_anemo,
        "the public room listed",
        &open,
        Some(&|c| c.name == "Open garden" && !c.encrypted),
    )
    .await;
    carol_anemo.handle.send(RoomCommand::Join {
        target: open.0.clone(),
        via: Vec::new(),
        reason: None,
    });
    carol_anemo
        .expect("joined the public room", |e| match e {
            BackendEvent::Room(RoomEvent::ConversationReady(id)) if *id == open => Some(()),
            _ => None,
        })
        .await;

    for anemo in [alice_anemo, bob_anemo, carol_anemo] {
        anemo.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn moderators_manage_members_addresses_and_access() {
    use caelum_core::{HistoryVisibility, JoinRule, Membership, ReportTarget};
    let hs = homeserver();
    let alice = unique("alice");
    let bob = unique("bob");
    for user in [&alice, &bob] {
        register(&hs, user).await;
    }
    let server = hs_name(&hs).await;
    let bob_id = format!("@{bob}:{server}");
    let alice_id = format!("@{alice}:{server}");
    let alice_anemo = Anemo::sign_in(&hs, &alice);
    let bob_anemo = Anemo::sign_in(&hs, &bob);

    alice_anemo.handle.send(RoomCommand::CreateRoom {
        name: "Town square".into(),
        private: false,
        invite: Vec::new(),
        space: None,
    });
    let room = alice_anemo.ready("the new room").await;
    alice_anemo
        .handle
        .send(ConversationCommand::OpenConversation(room.clone()));
    expect_details(
        &alice_anemo,
        "the owner's settings",
        &room,
        room_settings(|r| {
            r.join_rule == JoinRule::Public
                && r.can_change_aliases
                && r.can_change_join_rule
                && !r.encrypted
                && r.can_encrypt
                && r.can_kick(0)
                && r.can_ban(0)
                && r.can_delete_others()
        }),
    )
    .await;

    // Addresses: the first is the main one.
    let name = unique("town");
    let main = format!("#{name}:{server}");
    alice_anemo.handle.send(RoomCommand::AddAlias {
        conversation: room.clone(),
        alias: name.clone(),
    });
    expect_details(
        &alice_anemo,
        "the main address",
        &room,
        room_settings(|r| r.main_alias.as_deref() == Some(main.as_str())),
    )
    .await;
    let second = format!("#{name}-2:{server}");
    alice_anemo.handle.send(RoomCommand::AddAlias {
        conversation: room.clone(),
        alias: second.clone(),
    });
    expect_details(
        &alice_anemo,
        "another address",
        &room,
        room_settings(|r| r.alt_aliases == [second.clone()]),
    )
    .await;
    alice_anemo.handle.send(RoomCommand::SetMainAlias {
        conversation: room.clone(),
        alias: second.clone(),
    });
    expect_details(
        &alice_anemo,
        "the other address made main",
        &room,
        room_settings(|r| {
            r.main_alias.as_deref() == Some(second.as_str()) && r.alt_aliases == [main.clone()]
        }),
    )
    .await;
    alice_anemo.handle.send(RoomCommand::RemoveAlias {
        conversation: room.clone(),
        alias: main.clone(),
    });
    expect_details(
        &alice_anemo,
        "the first address removed",
        &room,
        room_settings(|r| r.alt_aliases.is_empty()),
    )
    .await;

    // Listed in the directory, Bob finds it there and joins.
    alice_anemo.handle.send(RoomCommand::SetPublished {
        conversation: room.clone(),
        published: true,
    });
    expect_details(
        &alice_anemo,
        "listed",
        &room,
        room_settings(|r| r.published == Some(true)),
    )
    .await;
    bob_anemo.handle.send(RoomCommand::ListPublicRooms {
        server: None,
        query: name.clone(),
        network: Default::default(),
        more: false,
    });
    let found = bob_anemo
        .expect("the room in the directory", |e| match e {
            BackendEvent::Room(RoomEvent::PublicRooms {
                rooms, error: None, ..
            }) => rooms.iter().find(|r| r.id == room).cloned(),
            BackendEvent::Room(RoomEvent::PublicRooms { error: Some(e), .. }) => {
                panic!("directory: {e}")
            }
            _ => None,
        })
        .await;
    assert_eq!(found.name, "Town square");
    assert_eq!(found.alias.as_deref(), Some(second.as_str()));
    bob_anemo.handle.send(RoomCommand::Join {
        target: found.alias.clone().unwrap(),
        via: Vec::new(),
        reason: None,
    });
    assert_eq!(bob_anemo.ready("joined").await, room);

    // Bob is found in the user directory, now that they share a room.
    alice_anemo
        .handle
        .send(AccountCommand::SearchUsers(bob.clone()));
    alice_anemo
        .expect("Bob in the user directory", |e| match e {
            BackendEvent::Account(AccountEvent::UserMatches { users, .. })
                if users.iter().any(|u| u.id == bob_id) =>
            {
                Some(())
            }
            _ => None,
        })
        .await;

    // Roles, set from the member list, which then follows every change.
    alice_anemo
        .handle
        .send(RoomCommand::ListMembers(room.clone()));
    alice_anemo
        .members("the member list", &room, |m| {
            m.iter().any(|m| m.id == bob_id)
        })
        .await;
    alice_anemo.handle.send(RoomCommand::SetPowerLevel {
        conversation: room.clone(),
        user: bob_id.clone(),
        level: 50,
    });
    alice_anemo
        .members("Bob a moderator", &room, |m| {
            m.iter()
                .any(|m| m.id == bob_id && m.power == 50 && m.role() == Some("Moderator"))
        })
        .await;
    alice_anemo.handle.send(RoomCommand::SetPowerLevel {
        conversation: room.clone(),
        user: bob_id.clone(),
        level: 0,
    });
    alice_anemo
        .members("Bob a member again", &room, |m| {
            m.iter().any(|m| m.id == bob_id && m.power == 0)
        })
        .await;

    // One the room has for its service, as a bridge says of its bot, is set
    // apart in the open list, until it no longer is.
    let other = OtherDevice::sign_in(&hs, &alice).await.client;
    other.sync_once(Default::default()).await.unwrap();
    let theirs = other.get_room(room.0.as_str().try_into().unwrap()).unwrap();
    for (serving, what) in [
        (serde_json::json!([bob_id]), "Bob there to serve"),
        (serde_json::json!([]), "Bob there to talk"),
    ] {
        let serves = serving != serde_json::json!([]);
        theirs
            .send_state_event_raw(
                "io.element.functional_members",
                "",
                serde_json::json!({ "service_members": serving }),
            )
            .await
            .unwrap();
        alice_anemo
            .members(what, &room, |m| {
                m.iter().any(|m| m.id == bob_id && m.serves == serves)
                    && m.iter().all(|m| m.id == bob_id || !m.serves)
            })
            .await;
    }

    // A new name shows in the open member list without asking again.
    bob_anemo
        .handle
        .send(AccountCommand::SetDisplayName("Robert".into()));
    alice_anemo
        .members("Bob renamed", &room, |m| {
            m.iter().any(|m| m.id == bob_id && m.name == "Robert")
        })
        .await;

    // Removing, banning and unbanning.
    alice_anemo.handle.send(RoomCommand::Kick {
        conversation: room.clone(),
        user: bob_id.clone(),
        reason: Some("Testing".into()),
    });
    alice_anemo
        .members("Bob removed", &room, |m| !m.iter().any(|m| m.id == bob_id))
        .await;
    bob_anemo.handle.send(RoomCommand::Join {
        target: room.0.clone(),
        via: Vec::new(),
        reason: None,
    });
    bob_anemo.ready("joined again").await;
    alice_anemo.handle.send(RoomCommand::Ban {
        conversation: room.clone(),
        user: bob_id.clone(),
        reason: None,
    });
    alice_anemo
        .members("Bob banned", &room, |m| {
            m.iter()
                .any(|m| m.id == bob_id && m.membership == Membership::Banned)
        })
        .await;
    alice_anemo.handle.send(RoomCommand::Unban {
        conversation: room.clone(),
        user: bob_id.clone(),
    });
    alice_anemo
        .members("Bob unbanned", &room, |m| !m.iter().any(|m| m.id == bob_id))
        .await;
    bob_anemo.handle.send(RoomCommand::Join {
        target: room.0.clone(),
        via: Vec::new(),
        reason: None,
    });
    bob_anemo.ready("joined after the ban").await;

    // A server that checks what people send, which another app chose. Here
    // there is none that says it is one.
    let has = |server: Option<&'static str>| {
        room_settings(move |r| r.can_set_policy_server && r.policy_server.as_deref() == server)
    };
    alice_anemo.handle.send(RoomCommand::SetPolicyServer {
        conversation: room.clone(),
        server: Some("policy.invalid".into()),
    });
    let error = alice_anemo
        .expect("that it cannot be asked", |e| match e {
            BackendEvent::Error(message) => Some(message.clone()),
            _ => None,
        })
        .await;
    assert!(error.contains("policy.invalid"), "{error}");
    let other = OtherDevice::sign_in(&hs, &alice).await.client;
    other.sync_once(Default::default()).await.unwrap();
    let theirs = other.get_room(room.0.as_str().try_into().unwrap());
    let key = "6yhHGKhCiXTSEN2ksjV7kX/N6rBQZ3Xb+M7LlC6NS+s";
    let chosen = serde_json::json!({ "via": "p.example", "public_keys": { "ed25519": key } });
    theirs
        .unwrap()
        .send_state_event_raw("m.room.policy", "", chosen)
        .await
        .unwrap();
    expect_details(
        &alice_anemo,
        "a policy server",
        &room,
        has(Some("p.example")),
    )
    .await;
    alice_anemo.handle.send(RoomCommand::SetPolicyServer {
        conversation: room.clone(),
        server: None,
    });
    expect_details(&alice_anemo, "none any more", &room, has(None)).await;

    // Who may join and read.
    alice_anemo.handle.send(RoomCommand::SetJoinRule {
        conversation: room.clone(),
        rule: JoinRule::Knock,
        spaces: Vec::new(),
    });
    expect_details(
        &alice_anemo,
        "knocking",
        &room,
        room_settings(|r| r.join_rule == JoinRule::Knock),
    )
    .await;
    alice_anemo.handle.send(RoomCommand::SetHistoryVisibility {
        conversation: room.clone(),
        visibility: HistoryVisibility::Joined,
    });
    expect_details(
        &alice_anemo,
        "history for members since they joined",
        &room,
        room_settings(|r| r.history == HistoryVisibility::Joined),
    )
    .await;
    alice_anemo.handle.send(EncryptionCommand::SetEncryption {
        conversation: room.clone(),
        enabled: true,
    });
    expect_details(
        &alice_anemo,
        "encrypted",
        &room,
        room_settings(|r| r.encrypted && !r.can_encrypt),
    )
    .await;
    alice_anemo.handle.send(RoomCommand::SetPublished {
        conversation: room.clone(),
        published: false,
    });
    expect_details(
        &alice_anemo,
        "unlisted",
        &room,
        room_settings(|r| r.published == Some(false)),
    )
    .await;

    // Bob, a member without rights, may change none of it.
    bob_anemo
        .handle
        .send(ConversationCommand::OpenConversation(room.clone()));
    expect_details(
        &bob_anemo,
        "a member's settings",
        &room,
        room_settings(|r| {
            !r.can_change_aliases
                && !r.can_change_join_rule
                && !r.can_kick(0)
                && !r.can_pin
                && !r.can_delete_others()
        }),
    )
    .await;

    // Reports.
    bob_anemo.handle.send(AccountCommand::Report {
        target: ReportTarget::Room(room.clone()),
        reason: "Testing room reports".into(),
    });
    bob_anemo.done("the room reported").await;
    bob_anemo.handle.send(AccountCommand::Report {
        target: ReportTarget::User(alice_id.clone()),
        reason: "Testing user reports".into(),
    });
    bob_anemo.done("the user reported").await;
    alice_anemo.handle.send(MessageCommand::SendText {
        conversation: room.clone(),
        body: "report me".into(),
        reply_to: None,
        mentions: Vec::new(),
        thread: None,
        preview: None,
    });
    let event_id = expect_timeline(&bob_anemo, "Alice's message", &room, |messages| {
        messages
            .iter()
            .find(|m| m.body == "report me")
            .and_then(|m| m.event_id.clone())
    })
    .await;
    bob_anemo.handle.send(AccountCommand::Report {
        target: ReportTarget::Message {
            conversation: room.clone(),
            event_id,
        },
        reason: String::new(),
    });
    bob_anemo.done("the message reported").await;

    // Bob says something Alice, a moderator, deletes.
    bob_anemo.handle.send(MessageCommand::SendText {
        conversation: room.clone(),
        body: "delete me".into(),
        reply_to: None,
        mentions: Vec::new(),
        thread: None,
        preview: None,
    });
    let bobs = expect_timeline(&alice_anemo, "Bob's message", &room, |messages| {
        messages
            .iter()
            .find(|m| m.body == "delete me" && m.event_id.is_some())
            .map(|m| m.id.clone())
    })
    .await;
    alice_anemo.handle.send(MessageCommand::DeleteMessage {
        conversation: room.clone(),
        message_id: bobs,
        reason: Some("off topic".into()),
    });
    expect_timeline(&bob_anemo, "his message deleted", &room, |messages| {
        let deleted = messages.iter().any(|m| {
            m.own && m.kind == MessageKind::Redacted && m.body == "Message deleted: off topic"
        });
        let left = messages.iter().any(|m| m.body == "delete me");
        (deleted && !left).then_some(())
    })
    .await;

    alice_anemo.stop().await;
    bob_anemo.stop().await;
}

/// A room's permissions, as its form has them.
async fn permissions(anemo: &Anemo, room: &ConversationId) -> caelum_core::SettingsForm {
    anemo
        .handle
        .send(RoomCommand::FetchSettingsForm(room.clone()));
    anemo
        .expect("the room's permissions", |e| match e {
            BackendEvent::Room(RoomEvent::SettingsForm {
                conversation,
                result,
            }) if conversation == room => Some(result.clone().unwrap()),
            _ => None,
        })
        .await
}

async fn set_permissions(
    anemo: &Anemo,
    room: &ConversationId,
    changes: &[(&str, &str)],
) -> Result<(), String> {
    anemo.handle.send(RoomCommand::SaveSettingsForm {
        conversation: room.clone(),
        changes: changes
            .iter()
            .map(|(name, value)| ((*name).into(), vec![(*value).into()]))
            .collect(),
    });
    anemo
        .expect("the answer to new permissions", |e| match e {
            BackendEvent::Room(RoomEvent::SettingsSaved {
                conversation,
                result,
            }) if conversation == room => Some(result.clone()),
            _ => None,
        })
        .await
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn permissions_and_servers_of_a_room_are_shown_and_changed() {
    use caelum_core::{SettingsForm, SettingsInput};
    let hs = homeserver();
    let (alice, bob) = (unique("alice"), unique("bob"));
    for user in [&alice, &bob] {
        register(&hs, user).await;
    }
    let server = hs_name(&hs).await;
    let bob_id = format!("@{bob}:{server}");
    let alice_anemo = Anemo::sign_in(&hs, &alice);
    let bob_anemo = Anemo::sign_in(&hs, &bob);
    alice_anemo.handle.send(RoomCommand::CreateRoom {
        name: "Council".into(),
        private: false,
        invite: Vec::new(),
        space: None,
    });
    let room = alice_anemo.ready("the new room").await;
    // They can be asked for before a sync tells of the room.
    permissions(&alice_anemo, &room).await;
    alice_anemo
        .handle
        .send(ConversationCommand::OpenConversation(room.clone()));
    expect_details(&alice_anemo, "permissions to show", &room, |d| {
        d.can_configure
    })
    .await;
    bob_anemo.handle.send(RoomCommand::Join {
        target: room.0.clone(),
        via: Vec::new(),
        reason: None,
    });
    assert_eq!(bob_anemo.ready("the room joined").await, room);

    let input = |form: &SettingsForm, name: &str| {
        let field = form.fields.iter().find(|f| f.name == name);
        field.map(|f| f.input.clone()).unwrap()
    };
    let form = permissions(&alice_anemo, &room).await;
    assert_eq!(input(&form, "messages"), SettingsInput::Level(0));
    assert_eq!(input(&form, "ban"), SettingsInput::Level(50));
    assert_eq!(
        input(&form, "acl_allow"),
        SettingsInput::Lines(vec!["*".into()])
    );
    assert_eq!(input(&form, "acl_deny"), SettingsInput::Lines(Vec::new()));

    // A level nobody has a name for, and what it is enough for.
    alice_anemo.handle.send(RoomCommand::SetPowerLevel {
        conversation: room.clone(),
        user: bob_id.clone(),
        level: 30,
    });
    let changes = [
        ("topic", "30"),
        ("kick", "60"),
        ("acl_deny", "spam.example"),
    ];
    set_permissions(&alice_anemo, &room, &changes)
        .await
        .unwrap();
    bob_anemo
        .handle
        .send(ConversationCommand::OpenConversation(room.clone()));
    expect_details(&bob_anemo, "Bob's rights", &room, |d| {
        let own = d.room.as_ref().map(|r| (r.own_power, r.kick_power));
        d.can_set_topic && !d.can_rename && own == Some((30, 60))
    })
    .await;

    // Bob sees all of it, and changes none.
    let form = permissions(&bob_anemo, &room).await;
    let fixed = |text: &str| SettingsInput::Fixed(text.into());
    assert_eq!(input(&form, "topic"), fixed("30"));
    assert_eq!(input(&form, "kick"), fixed("60"));
    assert_eq!(input(&form, "name"), fixed("50"));
    assert_eq!(input(&form, "acl_deny"), fixed("spam.example"));
    set_permissions(&bob_anemo, &room, &[("topic", "0")])
        .await
        .unwrap_err();

    // Nobody shuts themselves out.
    let refused = set_permissions(&alice_anemo, &room, &[("acl_deny", &server)]).await;
    assert!(refused.unwrap_err().contains(&server));
    let form = permissions(&alice_anemo, &room).await;
    assert_eq!(
        input(&form, "acl_deny"),
        SettingsInput::Lines(vec!["spam.example".into()])
    );
    alice_anemo.stop().await;
    bob_anemo.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn upgrading_a_room_points_its_members_to_the_new_one() {
    let hs = homeserver();
    let alice = unique("alice");
    let bob = unique("bob");
    for user in [&alice, &bob] {
        register(&hs, user).await;
    }
    let server = hs_name(&hs).await;
    let bob_id = format!("@{bob}:{server}");
    // A room on an old version, made by another of Alice's clients.
    let other = OtherDevice::sign_in(&hs, &alice).await.client;
    let mut create = create_room::v3::Request::new();
    create.name = Some("Old hall".into());
    create.room_version = Some("9".try_into().unwrap());
    create.invite = vec![bob_id.as_str().try_into().unwrap()];
    let old = ConversationId(
        other
            .create_room(create)
            .await
            .unwrap()
            .room_id()
            .to_string(),
    );

    let alice_anemo = Anemo::sign_in(&hs, &alice);
    let bob_anemo = Anemo::sign_in(&hs, &bob);
    expect_listed(&alice_anemo, "the old room", &old, Some(&|_| true)).await;
    expect_listed(
        &bob_anemo,
        "the invitation",
        &old,
        Some(&|c| c.invite.is_some()),
    )
    .await;
    bob_anemo.handle.send(ConversationCommand::AnswerInvite {
        conversation: old.clone(),
        accept: true,
    });
    bob_anemo.ready("joined").await;

    alice_anemo
        .handle
        .send(ConversationCommand::OpenConversation(old.clone()));
    expect_details(
        &alice_anemo,
        "an upgradable room",
        &old,
        room_settings(|r| r.version == "9" && r.can_upgrade && r.successor.is_none()),
    )
    .await;
    alice_anemo
        .handle
        .send(RoomCommand::UpgradeRoom(old.clone()));
    let new = alice_anemo.ready("the new room").await;
    assert_ne!(new, old);

    // Bob is told, and follows.
    bob_anemo
        .handle
        .send(ConversationCommand::OpenConversation(old.clone()));
    expect_details(
        &bob_anemo,
        "the successor",
        &old,
        room_settings(|r| r.successor.as_ref().is_some_and(|(id, _)| *id == new)),
    )
    .await;
    bob_anemo
        .handle
        .send(RoomCommand::OpenSuccessor(old.clone()));
    assert_eq!(bob_anemo.ready("in the new room").await, new);
    bob_anemo
        .handle
        .send(ConversationCommand::OpenConversation(new.clone()));
    expect_details(
        &bob_anemo,
        "the predecessor",
        &new,
        room_settings(|r| r.predecessor.as_ref() == Some(&old)),
    )
    .await;
    alice_anemo.stop().await;
    bob_anemo.stop().await;
}
