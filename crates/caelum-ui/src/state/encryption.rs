// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Encryption: verifying devices and people, keys and their backup.

use std::path::PathBuf;

use caelum_core::{
    AccountId, BackendCommand, ConversationSecurity, EncryptionCommand, IdentityChange, KeyTrust,
    VerificationPeer, VerificationStage,
};
use gpui::Context;

use super::{Account, ChatState, KeyFile, RecoveryTask};

impl ChatState {
    pub fn open_security(&self) -> Option<&ConversationSecurity> {
        self.active()?
            .rooms
            .security
            .get(self.active_conversation.as_ref()?)
    }

    pub fn set_encryption(&mut self, enabled: bool) {
        self.send_to_open(|conversation| EncryptionCommand::SetEncryption {
            conversation,
            enabled,
        });
    }

    pub fn set_key_trust(&mut self, owner: String, device: String, trust: KeyTrust) {
        self.send_to_open(|conversation| EncryptionCommand::SetKeyTrust {
            conversation,
            owner,
            device,
            trust,
        });
    }

    /// Asks to keep messages readable that come while the user is signed out,
    /// or no longer to.
    pub fn set_while_away(&mut self, account: &AccountId, command: EncryptionCommand) {
        if let Some(account) = self.account_mut(account)
            && let Some(state) = &mut account.crypto.while_away
        {
            state.busy = true;
            state.failed = None;
            account.send(command);
        }
    }

    /// Writes the account's message keys to the file at `path`, or reads
    /// them from there (Matrix).
    pub fn transfer_keys(
        &mut self,
        account: &AccountId,
        export: bool,
        path: PathBuf,
        passphrase: String,
    ) {
        if let Some(account) = self.account_mut(account) {
            account.crypto.key_file = Some(KeyFile::Working);
            account.send(if export {
                EncryptionCommand::ExportKeys { path, passphrase }
            } else {
                EncryptionCommand::ImportKeys { path, passphrase }
            });
        }
    }

    /// Sends a command to one account and applies `local` to it at once,
    /// so the UI reflects the request before the backend answers.
    fn command(
        &mut self,
        account: &AccountId,
        command: Option<BackendCommand>,
        local: impl FnOnce(&mut Account),
        cx: &mut Context<Self>,
    ) {
        if let Some(account) = self.account_mut(account) {
            if let Some(command) = command {
                account.send(command);
            }
            local(account);
            cx.notify();
        }
    }

    pub fn recover(&mut self, account: &AccountId, key: String, cx: &mut Context<Self>) {
        self.command(
            account,
            Some(BackendCommand::Encryption(EncryptionCommand::Recover(key))),
            |a| a.crypto.recovery = RecoveryTask::Unlocking,
            cx,
        );
    }

    /// Sets up recovery; `passphrase` unlocks it besides the key.
    pub fn enable_recovery(
        &mut self,
        account: &AccountId,
        passphrase: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.command(
            account,
            Some(BackendCommand::Encryption(
                EncryptionCommand::EnableRecovery { passphrase },
            )),
            |a| a.crypto.recovery = RecoveryTask::Enabling,
            cx,
        );
    }

    /// Resets a lost recovery key, or continues the reset with the
    /// password it asked for. `passphrase` is what the user chose to unlock
    /// recovery with at the start.
    pub fn reset_recovery(
        &mut self,
        account: &AccountId,
        password: Option<String>,
        passphrase: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.command(
            account,
            Some(BackendCommand::Encryption(
                EncryptionCommand::ResetRecovery {
                    password,
                    passphrase,
                },
            )),
            |a| a.crypto.recovery = RecoveryTask::Resetting,
            cx,
        );
    }

    pub fn login_grant(
        &mut self,
        account: &AccountId,
        action: caelum_core::GrantAction,
        cx: &mut Context<Self>,
    ) {
        self.command(
            account,
            Some(BackendCommand::Encryption(EncryptionCommand::GrantLogin(
                action,
            ))),
            |a| a.crypto.recovery = RecoveryTask::Grant(caelum_core::LoginGrant::Waiting),
            cx,
        );
    }

    pub fn clear_recovery(&mut self, account: &AccountId, cx: &mut Context<Self>) {
        let cancel = self
            .account(account)
            .is_some_and(|a| matches!(a.crypto.recovery, RecoveryTask::Grant(_)))
            .then_some(BackendCommand::Encryption(EncryptionCommand::GrantLogin(
                caelum_core::GrantAction::Cancel,
            )));
        self.command(
            account,
            cancel,
            |a| a.crypto.recovery = RecoveryTask::Idle,
            cx,
        );
    }

    pub fn start_verification(&mut self, account: &AccountId, cx: &mut Context<Self>) {
        self.command(
            account,
            Some(BackendCommand::Encryption(
                EncryptionCommand::StartVerification,
            )),
            |a| {
                a.crypto.verification = Some(VerificationStage::Waiting);
                a.crypto.verification_with = VerificationPeer::OwnDevice;
            },
            cx,
        );
    }

    /// Asks `user_id`, named `name`, to verify each other by comparing
    /// emojis (Matrix).
    pub fn verify_user(&mut self, user_id: String, name: String, cx: &mut Context<Self>) {
        let Some(account) = self.active_account.clone() else {
            return;
        };
        self.command(
            &account,
            Some(BackendCommand::Encryption(EncryptionCommand::VerifyUser(
                user_id,
            ))),
            |a| {
                a.crypto.verification = Some(VerificationStage::Waiting);
                a.crypto.verification_with = VerificationPeer::User(name);
            },
            cx,
        );
    }

    /// Treats a person whose verified identity changed as unverified.
    pub fn withdraw_verification(&mut self, user_id: String) {
        if let Some(account) = self.active() {
            account.send(EncryptionCommand::WithdrawVerification(user_id));
        }
    }

    /// Accepts that someone the user had not verified changed their
    /// identity.
    pub fn accept_identity(&mut self, user_id: String) {
        if let Some(account) = self.active() {
            account.send(EncryptionCommand::AcceptIdentity(user_id));
        }
    }

    /// People in the open conversation whose identity changed.
    pub fn open_identity_changes(&self) -> &[IdentityChange] {
        self.active()
            .zip(self.active_conversation.as_ref())
            .and_then(|(account, id)| account.rooms.identity_changes.get(id))
            .map_or(&[], Vec::as_slice)
    }

    /// Compares emojis instead of letting the other device scan the QR
    /// code.
    /// Hands over the QR code the camera read from the other side of the
    /// verification.
    pub fn scanned_qr(&mut self, account: &AccountId, code: Vec<u8>, cx: &mut Context<Self>) {
        self.command(
            account,
            Some(BackendCommand::Encryption(EncryptionCommand::ScannedQr(
                code,
            ))),
            |_| {},
            cx,
        );
    }

    pub fn verify_with_emojis(&mut self, account: &AccountId, cx: &mut Context<Self>) {
        self.command(
            account,
            Some(BackendCommand::Encryption(
                EncryptionCommand::VerifyWithEmojis,
            )),
            |a| a.crypto.verification = Some(VerificationStage::Starting),
            cx,
        );
    }

    pub fn accept_verification(&mut self, account: &AccountId, cx: &mut Context<Self>) {
        self.command(
            account,
            Some(BackendCommand::Encryption(
                EncryptionCommand::AcceptVerification,
            )),
            |a| a.crypto.verification = Some(VerificationStage::Starting),
            cx,
        );
    }

    pub fn confirm_verification(
        &mut self,
        account: &AccountId,
        matches: bool,
        cx: &mut Context<Self>,
    ) {
        self.command(
            account,
            Some(BackendCommand::Encryption(
                EncryptionCommand::ConfirmVerification(matches),
            )),
            |_| {},
            cx,
        );
    }

    /// Closes the verification dialog, cancelling the flow if it is still
    /// running.
    pub fn close_verification(&mut self, account: &AccountId, cx: &mut Context<Self>) {
        let running = self
            .account(account)
            .and_then(|a| a.crypto.verification.as_ref())
            .is_some_and(|stage| !stage.is_finished());
        self.command(
            account,
            running.then_some(BackendCommand::Encryption(
                EncryptionCommand::CancelVerification,
            )),
            |a| a.crypto.verification = None,
            cx,
        );
    }
}
