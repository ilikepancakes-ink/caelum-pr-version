// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Spaces and the rooms in them.

use caelum_core::{BackendEvent, ConversationCommand, ConversationId, RoomCommand, RoomEvent};

use crate::support::{
    Anemo, PIXEL_PNG, expect_details, expect_listed, homeserver, hs_name, register, room_settings,
    unique,
};

/// Waits for the space `id` among the user's, as `want` accepts it.
async fn expect_space(
    anemo: &Anemo,
    what: &str,
    id: &ConversationId,
    want: impl Fn(&caelum_core::Space) -> bool,
) {
    anemo
        .expect(what, |e| match e {
            BackendEvent::Room(RoomEvent::Spaces(spaces)) => {
                spaces.iter().any(|s| s.id == *id && want(s)).then_some(())
            }
            _ => None,
        })
        .await
}

/// Waits for the rooms `space` lists, as names, `*` marking suggested ones.
async fn expect_space_rooms(anemo: &Anemo, what: &str, space: &ConversationId, want: &[&str]) {
    anemo
        .expect(what, |e| match e {
            BackendEvent::Room(RoomEvent::SpaceRooms {
                space: s, rooms, ..
            }) if s == space => rooms
                .iter()
                .map(|r| match r.suggested {
                    true => format!("{}*", r.name),
                    false => r.name.clone(),
                })
                .eq(want.iter().map(|w| w.to_string()))
                .then_some(()),
            _ => None,
        })
        .await
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn a_space_is_arranged_and_described() {
    let hs = homeserver();
    let alice = unique("alice");
    register(&hs, &alice).await;
    let anemo = Anemo::sign_in(&hs, &alice);
    anemo.handle.send(RoomCommand::CreateSpace {
        name: "Garden".into(),
        private: true,
        invite: Vec::new(),
        space: None,
    });
    let space = anemo.ready("the space").await;
    expect_space(&anemo, "her rights in it", &space, |s| {
        s.can_set_topic && s.can_set_avatar && s.topic.is_none() && s.avatar.is_none()
    })
    .await;

    anemo.handle.send(RoomCommand::SetTopic {
        conversation: space.clone(),
        topic: "What *grows*".into(),
    });
    expect_space(&anemo, "its topic", &space, |s| {
        let formatted = s.formatted_topic.as_ref().map(|topic| topic.words());
        s.topic.as_deref() == Some("What *grows*") && formatted.as_deref() == Some("What grows")
    })
    .await;
    let png = anemo.dir.path().join("garden.png");
    std::fs::write(&png, PIXEL_PNG).unwrap();
    anemo.handle.send(RoomCommand::SetRoomAvatar {
        conversation: space.clone(),
        path: Some(png),
    });
    expect_space(&anemo, "its picture", &space, |s| s.avatar.is_some()).await;

    let mut rooms = Vec::new();
    for name in ["A", "B", "C"] {
        anemo.handle.send(RoomCommand::CreateRoom {
            name: name.into(),
            private: true,
            invite: Vec::new(),
            space: Some(space.clone()),
        });
        rooms.push(anemo.ready("a room in the space").await);
    }
    let [a, b, c] = &rooms[..] else {
        unreachable!()
    };
    anemo.handle.send(RoomCommand::ListSpaceRooms {
        space: space.clone(),
        more: false,
    });
    expect_space_rooms(&anemo, "the oldest first", &space, &["A", "B", "C"]).await;
    let place = |room: &ConversationId, after: Option<&ConversationId>| {
        anemo.handle.send(RoomCommand::MoveInSpace {
            space: space.clone(),
            room: room.clone(),
            after: after.cloned(),
        });
    };
    place(c, None);
    expect_space_rooms(&anemo, "the last one first", &space, &["C", "A", "B"]).await;
    // Two moves in a row, the second before the first syncs.
    place(a, Some(b));
    place(c, Some(b));
    expect_space_rooms(&anemo, "both moved", &space, &["B", "C", "A"]).await;
    let suggest = |suggested| {
        anemo.handle.send(RoomCommand::SetSuggested {
            space: space.clone(),
            room: c.clone(),
            suggested,
        });
    };
    suggest(true);
    expect_space_rooms(&anemo, "one suggested", &space, &["B", "C*", "A"]).await;
    suggest(false);
    expect_space_rooms(&anemo, "none suggested", &space, &["B", "C", "A"]).await;
    anemo.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn the_users_spaces_move_on_all_devices() {
    let hs = homeserver();
    let alice = unique("alice");
    register(&hs, &alice).await;
    let anemo = Anemo::sign_in(&hs, &alice);
    for name in ["A", "B", "C"] {
        anemo.handle.send(RoomCommand::CreateSpace {
            name: name.into(),
            private: true,
            invite: Vec::new(),
            space: None,
        });
        anemo.ready("a space").await;
    }
    let ordered = async |what: &str, on: &Anemo| {
        on.expect(what, |e| match e {
            BackendEvent::Room(RoomEvent::Spaces(spaces)) if spaces.len() == 3 => {
                Some(spaces.iter().map(|s| s.id.clone()).collect::<Vec<_>>())
            }
            _ => None,
        })
        .await
    };
    // Unordered ones go by their ID.
    let start = ordered("all spaces", &anemo).await;
    let [first, second, third] = &start[..] else {
        unreachable!()
    };
    assert!(start.is_sorted_by_key(|id| &id.0));
    let other = Anemo::sign_in(&hs, &alice);
    assert_eq!(ordered("them on another device", &other).await, start);

    let place = |space: &ConversationId, after: Option<&ConversationId>| {
        anemo.handle.send(RoomCommand::MoveSpace {
            space: space.clone(),
            after: after.cloned(),
        });
    };
    let expect_order = async |on: &Anemo, want: [&ConversationId; 3]| {
        on.expect("the new order", |e| match e {
            BackendEvent::Room(RoomEvent::Spaces(spaces)) => {
                spaces.iter().map(|s| &s.id).eq(want).then_some(())
            }
            _ => None,
        })
        .await;
    };
    place(third, None);
    expect_order(&anemo, [third, first, second]).await;
    expect_order(&other, [third, first, second]).await;
    // Two moves in a row, the second before the first syncs.
    place(third, Some(second));
    place(second, None);
    expect_order(&anemo, [second, first, third]).await;
    expect_order(&other, [second, first, third]).await;
    // Nothing to move gives the order as it is, for the UI to show again.
    place(second, None);
    expect_order(&anemo, [second, first, third]).await;
    anemo.stop().await;
    other.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn spaces_are_created_inside_spaces() {
    let hs = homeserver();
    let alice = unique("alice");
    register(&hs, &alice).await;
    let anemo = Anemo::sign_in(&hs, &alice);
    let mut spaces: Vec<ConversationId> = Vec::new();
    for (level, name) in ["Garden", "Beds", "Herbs"].into_iter().enumerate() {
        let parent = spaces.last().cloned();
        anemo.handle.send(RoomCommand::CreateSpace {
            name: name.into(),
            private: true,
            invite: Vec::new(),
            space: parent.clone(),
        });
        let space = anemo.ready("the space").await;
        // Each knows its level, the third as well, and may be changed.
        expect_space(&anemo, "the space at its level", &space, |s| {
            usize::from(s.level) == level && s.name == name && s.can_edit
        })
        .await;
        if let Some(parent) = parent {
            anemo.handle.send(RoomCommand::ListSpaceRooms {
                space: parent.clone(),
                more: false,
            });
            expect_space_rooms(&anemo, "it listed in its parent", &parent, &[name]).await;
        }
        spaces.push(space);
    }
    anemo.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs CAELUM_TEST_HOMESERVER"]
async fn members_of_a_space_join_its_rooms() {
    use caelum_core::JoinRule;

    let hs = homeserver();
    let (alice, bob) = (unique("alice"), unique("bob"));
    for user in [&alice, &bob] {
        register(&hs, user).await;
    }
    let bob_id = format!("@{bob}:{}", hs_name(&hs).await);
    let alice_anemo = Anemo::sign_in(&hs, &alice);
    let bob_anemo = Anemo::sign_in(&hs, &bob);

    // Alice makes a space, and a room in it that is for its members.
    alice_anemo.handle.send(RoomCommand::CreateSpace {
        name: "Garden".into(),
        private: true,
        invite: vec![bob_id],
        space: None,
    });
    let space = alice_anemo.ready("the new space").await;
    expect_space(&alice_anemo, "her space", &space, |s| {
        s.name == "Garden" && s.can_edit && s.can_rename && s.can_invite
    })
    .await;
    alice_anemo.handle.send(RoomCommand::CreateRoom {
        name: "Beds".into(),
        private: true,
        invite: Vec::new(),
        space: Some(space.clone()),
    });
    let room = alice_anemo.ready("the room in the space").await;
    expect_space(&alice_anemo, "the room listed in it", &space, |s| {
        s.rooms.contains(&room)
    })
    .await;
    alice_anemo
        .handle
        .send(ConversationCommand::OpenConversation(room.clone()));
    expect_details(
        &alice_anemo,
        "a room for the space's members",
        &room,
        room_settings(|r| {
            r.join_rule == JoinRule::Restricted
                && r.can_restrict
                && r.join_spaces.iter().map(|s| &s.id).eq([&space])
        }),
    )
    .await;

    // Bob is invited to the space only, and may not change it. He looks at
    // the room before he joins it.
    expect_listed(
        &bob_anemo,
        "the invitation",
        &space,
        Some(&|c| c.invite.is_some()),
    )
    .await;
    bob_anemo.handle.send(ConversationCommand::AnswerInvite {
        conversation: space.clone(),
        accept: true,
    });
    expect_space(&bob_anemo, "Bob's space", &space, |s| {
        !s.can_edit && !s.can_rename
    })
    .await;
    bob_anemo.handle.send(RoomCommand::PreviewRoom {
        target: room.0.clone(),
        via: Vec::new(),
    });
    let preview = bob_anemo
        .expect("the room before joining", |e| match e {
            BackendEvent::Room(RoomEvent::RoomPreview { target, result }) if *target == room.0 => {
                Some(result.clone())
            }
            _ => None,
        })
        .await
        .unwrap();
    assert_eq!(preview.room.name, "Beds");
    assert_eq!(preview.room.members, 1);
    assert!(!preview.room.joined && !preview.room.space && !preview.world_readable);
    assert_eq!(preview.join_rule, Some(JoinRule::Restricted));
    bob_anemo.handle.send(RoomCommand::Join {
        target: room.0.clone(),
        via: Vec::new(),
        reason: None,
    });
    assert_eq!(bob_anemo.ready("joined without an invitation").await, room);

    // Nothing can be seen of a room that does not exist.
    let nowhere = "#nowhere-at-all:localhost";
    bob_anemo.handle.send(RoomCommand::PreviewRoom {
        target: nowhere.into(),
        via: Vec::new(),
    });
    let failed = bob_anemo
        .expect("no such room", |e| match e {
            BackendEvent::Room(RoomEvent::RoomPreview { target, result }) if target == nowhere => {
                Some(result.is_err())
            }
            _ => None,
        })
        .await;
    assert!(failed);

    // Alice takes the room out of the space and puts it back.
    for listed in [false, true] {
        alice_anemo.handle.send(RoomCommand::SetInSpace {
            space: space.clone(),
            room: room.clone(),
            listed,
        });
        expect_space(&alice_anemo, "the changed space", &space, |s| {
            s.rooms.contains(&room) == listed
        })
        .await;
    }
    alice_anemo.handle.send(RoomCommand::SetJoinRule {
        conversation: room.clone(),
        rule: JoinRule::KnockRestricted,
        spaces: vec![space.clone()],
    });
    expect_details(
        &alice_anemo,
        "requests to join too",
        &room,
        room_settings(|r| r.join_rule == JoinRule::KnockRestricted && r.join_spaces.len() == 1),
    )
    .await;
    alice_anemo.stop().await;
    bob_anemo.stop().await;
}
