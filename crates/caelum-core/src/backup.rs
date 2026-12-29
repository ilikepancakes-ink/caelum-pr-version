// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Backups of the accounts and settings on this device, to set up another
//! one with, or this one again.
//!
//! A backup (`.caelum-backup`) is one file sealed with a passphrase the user
//! chooses (Argon2id and AES-256-GCM, as [`PassphraseSealer`] does it).
//! Inside are the accounts, with the passwords of those that sign in with
//! one each time, how the app looks, unsent drafts, and those of each
//! account's own files that its backend names as choices of the user
//! ([`Backend::settings_files`](crate::Backend::settings_files)).
//!
//! It holds nothing that makes this device the one it is: no session, no
//! access token, no encryption keys and no message store. Two devices with
//! the same keys would each move the other's ratchets on, and messages could
//! no longer be read. So a restored account always becomes a new device,
//! under a new [`AccountId`], which XMPP resources and client ids come from.
//! Older backups had all of those in them; reading one leaves them out.

use std::collections::BTreeMap;

use anyhow::{Result, anyhow, bail};
use serde::{Deserialize, Serialize};

use crate::model::AccountId;
use crate::passphrase::PassphraseSealer;
use crate::storage::{SecretSealer as _, Storage, StoredAccount, secret_keys};
use crate::{app, fs};

const MAGIC: &[u8] = b"caelum-backup-1\n";
/// 1 had sessions, keys and every file of an account in it.
const VERSION: u32 = 2;
/// How the app looks, and drafts.
const APP_FILES: [&str; 3] = ["display.json", "emoji.json", "drafts.json"];
/// The secrets that sign in rather than belong to a device.
const SECRETS: [&str; 1] = [secret_keys::XMPP_PASSWORD];

#[derive(Serialize, Deserialize)]
struct Manifest {
    /// The app it is from, by its slug.
    app: String,
    version: u32,
    accounts: Vec<StoredAccount>,
    /// Secrets by account and key.
    secrets: BTreeMap<String, BTreeMap<String, String>>,
}

/// What came back from a backup.
#[derive(Debug, Default)]
pub struct Restored {
    /// The accounts, each as a new device.
    pub accounts: Vec<StoredAccount>,
    /// Those left alone, as they are signed in here already.
    pub skipped: Vec<String>,
}

/// The backup, sealed with `passphrase`.
pub fn export(storage: &Storage, passphrase: &str) -> Result<Vec<u8>> {
    export_with(storage, passphrase, app::settings_files())
}

fn export_with(storage: &Storage, passphrase: &str, settings: &[&str]) -> Result<Vec<u8>> {
    if passphrase.chars().count() < 8 {
        bail!("The passphrase needs at least 8 characters.");
    }
    let accounts = storage.load_accounts();
    let root = storage.root();
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    let mut keep = |path: String| {
        if let Ok(bytes) = fs::read(root.join(&path)) {
            files.push((path, bytes));
        }
    };
    for name in APP_FILES {
        keep(name.to_owned());
    }
    let mut secrets = BTreeMap::new();
    for account in &accounts {
        for name in settings {
            keep(account_file(&account.id, name));
        }
        let own: BTreeMap<_, _> = SECRETS
            .iter()
            .filter_map(|key| Some(((*key).to_owned(), storage.secret(&account.id, key)?)))
            .collect();
        secrets.insert(account.id.0.clone(), own);
    }
    let manifest = serde_json::to_vec(&Manifest {
        app: app().slug.to_owned(),
        version: VERSION,
        accounts,
        secrets,
    })?;
    let mut plain = Vec::new();
    plain.extend((manifest.len() as u32).to_be_bytes());
    plain.extend(&manifest);
    plain.extend((files.len() as u32).to_be_bytes());
    for (path, bytes) in &files {
        plain.extend((path.len() as u16).to_be_bytes());
        plain.extend(path.as_bytes());
        plain.extend((bytes.len() as u64).to_be_bytes());
        plain.extend(bytes);
    }
    let sealed = PassphraseSealer::new(passphrase)?.seal(&plain)?;
    Ok([MAGIC, &sealed].concat())
}

/// Where a file of an account is, both in a backup and under the storage's
/// root.
fn account_file(id: &AccountId, name: &str) -> String {
    format!("accounts/{}/{name}", id.0)
}

fn take<'a>(bytes: &mut &'a [u8], n: usize) -> Result<&'a [u8]> {
    let (head, rest) = bytes
        .split_at_checked(n)
        .ok_or_else(|| anyhow!("The backup is damaged."))?;
    *bytes = rest;
    Ok(head)
}

/// Adds the accounts of a backup to `storage`, for the caller to start. Those
/// that are signed in here already stay as they are. How the app looks and
/// the drafts come back too where there was no account before.
pub fn restore(storage: &Storage, file: &[u8], passphrase: &str) -> Result<Restored> {
    restore_with(storage, file, passphrase, app::settings_files())
}

fn restore_with(
    storage: &Storage,
    file: &[u8],
    passphrase: &str,
    settings: &[&str],
) -> Result<Restored> {
    let sealed = file
        .strip_prefix(MAGIC)
        .ok_or_else(|| anyhow!("That is not a backup of {}.", app().name))?;
    let sealer = PassphraseSealer::of(sealed, passphrase)?
        .ok_or_else(|| anyhow!("The passphrase is wrong, or the backup is damaged."))?;
    let plain = sealer.open(sealed)?;
    let mut rest = &plain[..];
    let length = u32::from_be_bytes(take(&mut rest, 4)?.try_into()?) as usize;
    let manifest: Manifest = serde_json::from_slice(take(&mut rest, length)?)?;
    if manifest.app != app().slug {
        bail!("That backup is of another app, not of {}.", app().name);
    }
    if !(1..=VERSION).contains(&manifest.version) {
        bail!("That backup is of a newer version of {}.", app().name);
    }
    let count = u32::from_be_bytes(take(&mut rest, 4)?.try_into()?);
    let mut files = BTreeMap::new();
    for _ in 0..count {
        let length = u16::from_be_bytes(take(&mut rest, 2)?.try_into()?) as usize;
        let path = String::from_utf8_lossy(take(&mut rest, length)?).into_owned();
        let length = u64::from_be_bytes(take(&mut rest, 8)?.try_into()?);
        files.insert(path, take(&mut rest, usize::try_from(length)?)?);
    }

    let here = storage.load_accounts();
    let mut restored = Restored::default();
    // What the accounts were called, and are now.
    let mut renamed = Vec::new();
    for old in &manifest.accounts {
        if old.protocol != app().protocol {
            continue;
        }
        if here.iter().any(|account| account.user_id == old.user_id) {
            restored.skipped.push(old.user_id.clone());
            continue;
        }
        let own = manifest.secrets.get(&old.id.0);
        let secrets = SECRETS.map(|key| (key, own.and_then(|own| own.get(key))));
        let account = StoredAccount {
            id: AccountId::generate(old.protocol),
            needs_sign_in: secrets.iter().all(|(_, value)| value.is_none()),
            ..old.clone()
        };
        // Only the files known to be settings, whatever else is in it.
        let dir = storage.account_dir(&account.id)?;
        for name in settings {
            if let Some(bytes) = files.get(&account_file(&old.id, name)) {
                fs::write(dir.join(name), bytes)?;
            }
        }
        for (key, value) in secrets {
            if let Some(value) = value {
                storage.set_secret(&account.id, key, value)?;
            }
        }
        // Last, so that an account is only listed once it is complete.
        storage.save_account(account.clone())?;
        renamed.push((old.id.0.clone(), account.id.0.clone()));
        restored.accounts.push(account);
    }
    if here.is_empty() {
        for name in APP_FILES {
            let Some(text) = files.get(name).and_then(|b| std::str::from_utf8(b).ok()) else {
                continue;
            };
            // They name accounts by their ids, which are random.
            let text = renamed.iter().fold(text.to_owned(), |text, (old, new)| {
                text.replace(&format!("\"{old}\""), &format!("\"{new}\""))
            });
            fs::write(storage.root().join(name), text.as_bytes())?;
        }
    }
    Ok(restored)
}

/// What to call the file.
pub fn suggested_name() -> String {
    format!("{}.caelum-backup", app().slug)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Protocol;

    const SETTINGS: [&str; 1] = ["settings.json"];
    const PASSPHRASE: &str = "correct horse";

    fn fresh() -> (tempfile::TempDir, Storage) {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage::new(dir.path(), false).unwrap();
        (dir, storage)
    }

    /// Storage with an account that has everything a device has.
    fn signed_in() -> (tempfile::TempDir, Storage, AccountId) {
        let (dir, storage) = fresh();
        let id = AccountId::generate(app().protocol);
        let account = StoredAccount {
            id: id.clone(),
            protocol: app().protocol,
            user_id: "@vel:example.org".into(),
            server: "https://example.org".into(),
            needs_sign_in: false,
        };
        storage.save_account(account).unwrap();
        for key in [
            secret_keys::MATRIX_SESSION,
            secret_keys::MATRIX_STORE_PASSPHRASE,
            secret_keys::XMPP_PASSWORD,
            secret_keys::XMPP_TOKEN,
            secret_keys::XMPP_OMEMO_KEY,
        ] {
            storage.set_secret(&id, key, key).unwrap();
        }
        let own = storage.account_dir(&id).unwrap();
        for dir in ["matrix", "omemo"] {
            fs::create_dir_all(own.join(dir)).unwrap();
        }
        for file in [
            "settings.json",
            "matrix/matrix-sdk-crypto.sqlite3",
            "omemo/state",
            "xmpp-session.json",
        ] {
            fs::write(own.join(file), b"{}").unwrap();
        }
        let drafts = format!(r#"[{{"account":"{}","text":"hi"}}]"#, id.0);
        fs::write(storage.root().join("drafts.json"), drafts).unwrap();
        (dir, storage, id)
    }

    /// The files under an account's directory.
    fn files(storage: &Storage, id: &AccountId) -> Vec<String> {
        let entries = fs::read_dir(storage.account_dir(id).unwrap()).unwrap();
        let names = entries.into_iter().map(|entry| {
            let name = entry.path.file_name().unwrap();
            name.to_string_lossy().into_owned()
        });
        names.collect()
    }

    fn is_a_new_device(storage: &Storage, old: &AccountId, restored: &Restored) {
        let [account] = &restored.accounts[..] else {
            panic!("{restored:?}")
        };
        assert_ne!(&account.id, old);
        assert!(!account.needs_sign_in);
        assert_eq!(account.user_id, "@vel:example.org");
        assert_eq!(storage.load_accounts(), restored.accounts);
        let secret = |key| storage.secret(&account.id, key);
        assert!(secret(secret_keys::XMPP_PASSWORD).is_some());
        for key in [
            secret_keys::MATRIX_SESSION,
            secret_keys::MATRIX_STORE_PASSPHRASE,
            secret_keys::XMPP_TOKEN,
            secret_keys::XMPP_OMEMO_KEY,
        ] {
            assert_eq!(secret(key), None, "{key}");
        }
        assert_eq!(files(storage, &account.id), ["settings.json"]);
    }

    #[test]
    fn a_restored_account_is_a_new_device() {
        let (_dir, storage, id) = signed_in();
        let file = export_with(&storage, PASSPHRASE, &SETTINGS).unwrap();

        let (_dir, new) = fresh();
        assert!(restore_with(&new, &file, "wrong horse", &SETTINGS).is_err());
        assert_eq!(new.load_accounts(), []);
        let restored = restore_with(&new, &file, PASSPHRASE, &SETTINGS).unwrap();
        is_a_new_device(&new, &id, &restored);
        // Drafts follow the account.
        let drafts = fs::read(new.root().join("drafts.json")).unwrap();
        let drafts = String::from_utf8(drafts).unwrap();
        assert!(drafts.contains(&restored.accounts[0].id.0));
        assert!(!drafts.contains(&id.0));
    }

    /// Nothing of the device is in the file to begin with.
    #[test]
    fn a_backup_has_no_keys_in_it() {
        let (_dir, storage, _) = signed_in();
        let file = export_with(&storage, PASSPHRASE, &SETTINGS).unwrap();
        let sealed = file.strip_prefix(MAGIC).unwrap();
        let sealer = PassphraseSealer::of(sealed, PASSPHRASE).unwrap().unwrap();
        let plain = sealer.open(sealed).unwrap();
        let plain = String::from_utf8_lossy(&plain);
        assert!(plain.contains("xmpp-password"));
        for of_device in [
            "matrix-session",
            "store-passphrase",
            "xmpp-token",
            "omemo",
            "sqlite",
        ] {
            assert!(!plain.contains(of_device), "{of_device}");
        }
    }

    /// The first backups had the whole device in them.
    #[test]
    fn an_old_backup_makes_a_new_device_too() {
        let (_dir, storage, id) = signed_in();
        let secrets = [
            secret_keys::MATRIX_SESSION,
            secret_keys::XMPP_PASSWORD,
            secret_keys::XMPP_OMEMO_KEY,
        ];
        let manifest = serde_json::json!({
            "app": app().slug,
            "version": 1,
            "accounts": [{
                "id": id, "protocol": app().protocol,
                "user_id": "@vel:example.org", "server": "",
            }],
            "secrets": { &id.0: BTreeMap::from(secrets.map(|key| (key, key))) },
            "notes": [],
        });
        let manifest = serde_json::to_vec(&manifest).unwrap();
        let mut plain = (manifest.len() as u32).to_be_bytes().to_vec();
        plain.extend(manifest);
        let paths = [
            account_file(&id, "settings.json"),
            account_file(&id, "matrix/matrix-sdk-crypto.sqlite3"),
            account_file(&id, "../../escaped.json"),
        ];
        plain.extend((paths.len() as u32).to_be_bytes());
        for path in &paths {
            plain.extend((path.len() as u16).to_be_bytes());
            plain.extend(path.as_bytes());
            plain.extend(2u64.to_be_bytes());
            plain.extend(b"{}");
        }
        let sealed = PassphraseSealer::new(PASSPHRASE).unwrap().seal(&plain);
        let file = [MAGIC, &sealed.unwrap()].concat();
        drop(storage);

        let (_dir, new) = fresh();
        let restored = restore_with(&new, &file, PASSPHRASE, &SETTINGS).unwrap();
        is_a_new_device(&new, &id, &restored);
        assert!(!fs::exists(new.root().join("escaped.json")));
    }

    /// Matrix accounts have no password kept.
    #[test]
    fn without_a_password_the_user_signs_in() {
        let (_dir, storage, id) = signed_in();
        storage.delete_secret(&id, secret_keys::XMPP_PASSWORD);
        let file = export_with(&storage, PASSPHRASE, &SETTINGS).unwrap();
        let (_dir, new) = fresh();
        restore_with(&new, &file, PASSPHRASE, &SETTINGS).unwrap();
        assert!(new.load_accounts()[0].needs_sign_in);
    }

    #[test]
    fn an_account_signed_in_here_stays_as_it_is() {
        let (_dir, storage, id) = signed_in();
        let file = export_with(&storage, PASSPHRASE, &SETTINGS).unwrap();
        fs::write(storage.root().join("drafts.json"), b"[]").unwrap();
        let restored = restore_with(&storage, &file, PASSPHRASE, &SETTINGS).unwrap();
        assert!(restored.accounts.is_empty());
        assert_eq!(restored.skipped, ["@vel:example.org"]);
        assert_eq!(storage.load_accounts()[0].id, id);
        assert!(storage.secret(&id, secret_keys::MATRIX_SESSION).is_some());
        let drafts = fs::read(storage.root().join("drafts.json")).unwrap();
        assert_eq!(drafts, b"[]");
    }

    #[test]
    fn only_a_backup_of_this_app_is_read() {
        let (_dir, storage) = fresh();
        assert!(export(&storage, "short").is_err());
        // Conversations' backups begin with their version.
        assert!(restore(&storage, &[0, 0, 0, 2, 0, 13], PASSPHRASE).is_err());
        let other = match app().protocol {
            Protocol::Matrix => "vireo",
            Protocol::Xmpp => "anemo",
        };
        let manifest = serde_json::json!({
            "app": other, "version": 2, "accounts": [], "secrets": {},
        });
        let manifest = serde_json::to_vec(&manifest).unwrap();
        let mut plain = (manifest.len() as u32).to_be_bytes().to_vec();
        plain.extend(manifest);
        plain.extend(0u32.to_be_bytes());
        let sealed = PassphraseSealer::new(PASSPHRASE).unwrap().seal(&plain);
        let file = [MAGIC, &sealed.unwrap()].concat();
        let refused = restore(&storage, &file, PASSPHRASE).unwrap_err();
        assert!(refused.to_string().contains("another app"));
    }
}
