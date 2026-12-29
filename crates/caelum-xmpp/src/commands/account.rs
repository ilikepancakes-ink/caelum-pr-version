// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The user's account, its sessions and the people it knows.

use anyhow::Result;
use caelum_core::{AccountCommand, Protocol};
use tokio_xmpp::jid::BareJid;

use crate::Session;

impl Session {
    pub(super) async fn account_command(&mut self, command: AccountCommand) -> Result<()> {
        match command {
            AccountCommand::AddContact(address) => self.add_contact(&address).await?,
            AccountCommand::RemoveContact(conversation) => {
                self.remove_contact(&BareJid::new(&conversation.0)?).await?
            }
            AccountCommand::AnswerContactRequest {
                conversation,
                accept,
            } => {
                self.answer_contact_request(BareJid::new(&conversation.0)?, accept)
                    .await?
            }
            AccountCommand::SetIgnored { user, ignored } => {
                self.set_blocked(&user, ignored).await?
            }
            AccountCommand::Report { target, reason } => self.report(target, &reason).await?,
            AccountCommand::ChangePassword { current, new } => {
                self.change_password(&current, &new).await?
            }
            AccountCommand::DeleteAccount { password } => self.delete_account(&password).await?,
            AccountCommand::SetOwnAvatar(path) => self.set_own_avatar(path).await?,
            AccountCommand::SetDisplayName(name) => self.set_display_name(&name).await?,
            AccountCommand::SearchUsers(query) => self.search_users(query).await?,
            AccountCommand::SetPresence(own) => self.set_presence(own).await?,
            AccountCommand::SetReceipts(receipts) => self.set_receipts(receipts),
            command @ (AccountCommand::ListDevices
            | AccountCommand::RenameDevice { .. }
            | AccountCommand::SignOutDevices { .. }
            | AccountCommand::SignOutEverywhere
            | AccountCommand::ShareTimeZone(_)
            | AccountCommand::ShareCalls(_)
            | AccountCommand::UsedEmoji(_)
            | AccountCommand::SetPrivateReceipts(_)
            | AccountCommand::SetLoadsHistory(_)
            | AccountCommand::SetVerifiedOnly(_)
            | AccountCommand::RefuseAllInvites(_)
            | AccountCommand::FilterInvites { .. }
            | AccountCommand::FollowPolicyList { .. }
            | AccountCommand::SetMediaPreviews(_)
            | AccountCommand::SetNotifyDefault { .. }
            | AccountCommand::SetKeyword { .. }
            | AccountCommand::SetPersonLevel { .. }
            | AccountCommand::ChangeRule { .. }
            | AccountCommand::SetAlert { .. }
            | AccountCommand::SetAllNotificationsOff(_)
            | AccountCommand::FindSupport
            | AccountCommand::ListAddresses
            | AccountCommand::AddAddress(_)
            | AccountCommand::ConfirmAddress { .. }
            | AccountCommand::CancelAddress
            | AccountCommand::RemoveAddress(_)
            | AccountCommand::ListMutualRooms(_)
            | AccountCommand::LookUpServerAccount(_)
            | AccountCommand::SetSuspended { .. }
            | AccountCommand::SetLocked { .. }) => {
                caelum_core::unsupported(Protocol::Xmpp, &command)
            }
        }
        Ok(())
    }
}
