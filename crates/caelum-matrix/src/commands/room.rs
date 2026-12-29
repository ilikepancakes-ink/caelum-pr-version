// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Finding, making and managing group conversations.

use anyhow::Result;
use caelum_core::{Protocol, RoomCommand};

use crate::{Session, manage};

impl Session {
    pub(super) async fn room_command(&mut self, command: RoomCommand) -> Result<()> {
        match command {
            RoomCommand::CreateRoom {
                name,
                private,
                invite,
                space,
            } => self.errand_for_conversation(move |server| async move {
                server.create_room(&name, private, &invite, space).await
            }),
            RoomCommand::CreateSpace {
                name,
                private,
                invite,
                space,
            } => self.errand_for_conversation(move |server| async move {
                server.create_space(&name, private, &invite, space).await
            }),
            RoomCommand::SetInSpace {
                space,
                room,
                listed,
            } => {
                self.errand(
                    move |server| async move { server.set_in_space(space, room, listed).await },
                )
            }
            RoomCommand::MoveInSpace { space, room, after } => self.errand(
                move |server| async move { server.move_in_space(space, room, after).await },
            ),
            RoomCommand::MoveSpace { space, after } => {
                self.errand(move |server| async move { server.move_space(&space, after).await })
            }
            RoomCommand::SetSuggested {
                space,
                room,
                suggested,
            } => self.errand(move |server| async move {
                server.set_suggested(space, room, suggested).await
            }),
            RoomCommand::PreviewRoom { target, via } => self.preview_room(target, &via),
            RoomCommand::Visit(preview) => self.visit(*preview)?,
            RoomCommand::Invite {
                conversation,
                address,
                reason,
            } => self.errand(move |server| async move {
                server.invite(&conversation, &address, reason).await
            }),
            RoomCommand::Rename { conversation, name } => {
                self.errand(move |server| async move { server.rename(&conversation, &name).await })
            }
            RoomCommand::SetTopic {
                conversation,
                topic,
            } => self
                .errand(move |server| async move { server.set_topic(&conversation, &topic).await }),
            RoomCommand::FindMembers {
                conversation,
                query,
            } => self.find_members(conversation, query)?,
            RoomCommand::ListMembers(conversation) => self.list_members(conversation)?,
            RoomCommand::ListSpaceRooms { space, more } => match &self.space_listing {
                Some(listing) if more && listing.space == space => listing.more(),
                _ => self.list_space(space).await?,
            },
            RoomCommand::Join {
                target,
                via,
                reason,
            } => {
                // Now, as the user goes on to look at other rooms.
                let via = self.via(target.trim(), &via);
                let entering = self.server.joining.start_at(&self.client, target.trim());
                self.errand_for_conversation(move |server| async move {
                    server.join(target, via, reason, entering).await
                })
            }
            RoomCommand::FetchSettingsForm(conversation) => self
                .errand(move |server| async move { server.fetch_permissions(conversation).await }),
            RoomCommand::SaveSettingsForm {
                conversation,
                changes,
            } => self.errand(move |server| async move {
                server.save_permissions(conversation, changes).await
            }),
            // Room nicknames are not offered.
            // Nor closing rooms, and who may write goes by their level.
            command @ (RoomCommand::SetNickname { .. }
            | RoomCommand::DestroyRoom(_)
            | RoomCommand::AskToWrite(_)
            | RoomCommand::AnswerAskToWrite { .. }
            | RoomCommand::SetVoice { .. }) => caelum_core::unsupported(Protocol::Matrix, &command),
            RoomCommand::SetRoomAvatar { conversation, path } => {
                self.errand(move |server| async move {
                    server.set_room_avatar(&conversation, path).await
                })
            }
            RoomCommand::SetPinned {
                conversation,
                event_id,
                pinned,
            } => self.errand(move |server| async move {
                server.set_pinned(&conversation, &event_id, pinned).await
            }),
            RoomCommand::ListPublicRooms {
                server,
                query,
                network,
                more,
            } => self.browse(move |here| async move {
                here.list_public_rooms(server, query, network, more).await
            }),
            RoomCommand::Kick {
                conversation,
                user,
                reason,
            } => self.errand(move |server| async move {
                server
                    .moderate(&conversation, &user, manage::Moderation::Kick(reason))
                    .await
            }),
            RoomCommand::Ban {
                conversation,
                user,
                reason,
            } => self.errand(move |server| async move {
                server
                    .moderate(&conversation, &user, manage::Moderation::Ban(reason))
                    .await
            }),
            RoomCommand::Unban { conversation, user } => self.errand(move |server| async move {
                server
                    .moderate(&conversation, &user, manage::Moderation::Unban)
                    .await
            }),
            RoomCommand::SetPowerLevel {
                conversation,
                user,
                level,
            } => self.errand(move |server| async move {
                server.set_power_level(&conversation, &user, level).await
            }),
            RoomCommand::SetJoinRule {
                conversation,
                rule,
                spaces,
            } => self.errand(move |server| async move {
                server.set_join_rule(&conversation, rule, spaces).await
            }),
            RoomCommand::SetHistoryVisibility {
                conversation,
                visibility,
            } => self.errand(move |server| async move {
                server
                    .set_history_visibility(&conversation, visibility)
                    .await
            }),
            RoomCommand::SetPublished {
                conversation,
                published,
            } => self.errand(move |server| async move {
                server.set_published(&conversation, published).await
            }),
            RoomCommand::AddAlias {
                conversation,
                alias,
            } => self
                .errand(move |server| async move { server.add_alias(&conversation, &alias).await }),
            RoomCommand::RemoveAlias {
                conversation,
                alias,
            } => self.errand(move |server| async move {
                server.remove_alias(&conversation, &alias).await
            }),
            RoomCommand::SetMainAlias {
                conversation,
                alias,
            } => self.errand(move |server| async move {
                server.set_main_alias(&conversation, &alias).await
            }),
            RoomCommand::SetMessageLifetime {
                conversation,
                max_ms,
            } => self.errand(move |server| async move {
                server.set_message_lifetime(&conversation, max_ms).await
            }),
            RoomCommand::SetPolicyServer {
                conversation,
                server,
            } => self.set_policy_server(&conversation, server)?,
            RoomCommand::UpgradeRoom(conversation) => {
                self.errand(move |server| async move { server.upgrade_room(&conversation).await })
            }
            RoomCommand::OpenSuccessor(conversation) => self.open_successor(&conversation)?,
        }
        Ok(())
    }
}
