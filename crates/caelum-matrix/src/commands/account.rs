// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The user's account, its sessions and the people it knows.

use anyhow::Result;
use caelum_core::{AccountCommand, Protocol};

use crate::{Session, notify, strangers};

impl Session {
    pub(super) fn account_command(&mut self, command: AccountCommand) -> Result<()> {
        match command {
            AccountCommand::AddContact(address) => {
                self.errand_for_conversation(move |server| async move {
                    server.start_direct_chat(&address).await
                })
            }
            // Matrix has no contact list, and no receipts for what arrived.
            command @ (AccountCommand::AnswerContactRequest { .. }
            | AccountCommand::RemoveContact(_)
            | AccountCommand::SetReceipts(_)) => {
                caelum_core::unsupported(Protocol::Matrix, &command)
            }
            AccountCommand::DeleteAccount { .. } | AccountCommand::SignOutEverywhere => {
                unreachable!()
            }
            AccountCommand::SetDisplayName(name) => {
                self.errand(move |server| async move { server.set_display_name(&name).await })
            }
            AccountCommand::SetOwnAvatar(path) => {
                self.errand(move |server| async move { server.set_own_avatar(path).await })
            }
            AccountCommand::ChangePassword { current, new } => self
                .errand(move |server| async move { server.change_password(&current, &new).await }),
            AccountCommand::SetPresence(own) => {
                self.errand(move |server| async move { server.set_presence(own).await })
            }
            AccountCommand::ShareTimeZone(share) => {
                self.errand(move |server| async move { server.share_time_zone(share).await })
            }
            AccountCommand::ShareCalls(share) => self.share_calls(share)?,
            AccountCommand::UsedEmoji(emoji) => self.picked_emoji.add(&self.client, emoji),
            AccountCommand::ListDevices => self.server.list_devices(),
            AccountCommand::RenameDevice { device, name } => {
                self.errand(move |server| async move { server.rename_device(&device, &name).await })
            }
            AccountCommand::SignOutDevices { devices, password } => {
                self.errand(move |server| async move {
                    server.sign_out_devices(devices, password).await
                })
            }
            AccountCommand::SetIgnored { user, ignored } => {
                self.errand(move |server| async move { server.set_ignored(&user, ignored).await })
            }
            AccountCommand::Report { target, reason } => {
                self.errand(move |server| async move { server.report(target, reason).await })
            }
            AccountCommand::SetPrivateReceipts(private) => self.set_private_receipts(private)?,
            AccountCommand::SetLoadsHistory(on) => self.set_loads_history(on)?,
            AccountCommand::SetVerifiedOnly(on) => self.set_verified_only(on)?,
            AccountCommand::RefuseAllInvites(refuse) => self.errand(move |server| async move {
                strangers::refuse_all_invites(&server.client, refuse).await
            }),
            AccountCommand::FilterInvites { from, filter } => {
                self.errand(move |server| async move {
                    strangers::filter_invites(&server.client, &from, filter).await
                })
            }
            AccountCommand::FollowPolicyList { list, follow } => {
                self.follow_policy_list(list, follow)
            }
            AccountCommand::SetMediaPreviews(chosen) => self.errand(move |server| async move {
                strangers::set_previews(&server.client, chosen).await
            }),
            AccountCommand::SetNotifyDefault { direct, level } => {
                self.errand(move |server| async move {
                    notify::set_default(&server.notify_settings, direct, level).await?;
                    server.send_notify_defaults().await;
                    Ok(())
                })
            }
            AccountCommand::SetKeyword { keyword, on } => self.errand(move |server| async move {
                notify::set_keyword(&server.notify_settings, &keyword, on).await?;
                server.send_notify_defaults().await;
                Ok(())
            }),
            AccountCommand::SetAlert { about, alert } => self.errand(move |server| async move {
                // The sync brings what it became.
                notify::set_alert(&server.client, &server.notify_settings, about, alert).await
            }),
            AccountCommand::SetPersonLevel { user, level } => {
                self.errand(move |server| async move {
                    let user = crate::manage::user_id(&user)?;
                    notify::set_person(&server.client, &server.notify_settings, user, level).await
                })
            }
            AccountCommand::ChangeRule { id, on } => self.errand(move |server| async move {
                notify::change_rule(&server.client, &id, on).await
            }),
            AccountCommand::SetAllNotificationsOff(off) => self.errand(move |server| async move {
                notify::set_all_off(&server.notify_settings, off).await?;
                server.send_notify_defaults().await;
                Ok(())
            }),
            AccountCommand::FindSupport => self.find_support(),
            AccountCommand::ListAddresses => self.server.list_addresses(),
            AccountCommand::AddAddress(address) => self.errand(move |server| async move {
                server.add_address(address).await;
                Ok(())
            }),
            AccountCommand::ConfirmAddress { code, password } => {
                self.errand(move |server| async move {
                    server.confirm_address(code, &password).await;
                    Ok(())
                })
            }
            AccountCommand::CancelAddress => self.errand(|server| async move {
                server.cancel_address().await;
                Ok(())
            }),
            AccountCommand::RemoveAddress(address) => {
                self.errand(move |server| async move { server.remove_address(address).await })
            }
            AccountCommand::SearchUsers(query) => self.server.search_users(query),
            AccountCommand::ListMutualRooms(user) => self.list_mutual_rooms(user)?,
            AccountCommand::LookUpServerAccount(user) => self.server.look_up_account(user)?,
            AccountCommand::SetSuspended { user, suspended } => self
                .errand(move |server| async move { server.suspend_account(user, suspended).await }),
            AccountCommand::SetLocked { user, locked } => {
                self.errand(move |server| async move { server.lock_account(user, locked).await })
            }
        }
        Ok(())
    }
}
