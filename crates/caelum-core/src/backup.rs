// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Backups of the account information, keys and configuration on this
//! device, and imports of other clients' backups.
//!
//! A Caelum backup (`.caelum-backup`) is one file sealed with a
//! passphrase the user chooses (Argon2id + AES-256-GCM, the same
//! sealer as the locked secrets file). Inside: a manifest naming the
//! accounts and their secrets, the configuration files at the storage
//! root, and each account's own files. Caches (media, avatars,
//! stickers, the Matrix search index) and live Matrix SQLite stores
//! are left out; a Matrix account restored without its store signs in
//! as a new device and needs recovery, which the manifest says.
//!
//! A Conversations or Cheogram backup (`.ceb`) is read too: its
//! header, PBKDF2-HMAC-SHA1 of the account password, AES-128-GCM,
//! gzip, and version 2's JSON rows (version 1's INSERT statements are
//! refused by name). The account and its password come over; its
//! OMEMO device does not yet, because libsignal's records have no
//! bridge into caelum-omemo's state yet, and the summary says so.

use std::collections::BTreeMap;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow, bail};
use serde::{Deserialize, Serialize};

use crate::model::{AccountId, Protocol};
use crate::passphrase::PassphraseSealer;
use crate::storage::{SecretSealer as _, Storage, StoredAccount, secret_keys};
use crate::{app, fs};

const MAGIC: &[u8] = b"caelum-backup-1\n";
/// Configuration at the storage root worth keeping.
const ROOT_FILES: [&str; 6] = [
    "display.json",
    "emoji.json",
    "saved-gifs.json",
    "gif-search.json",
    "drafts.json",
    "accounts.json",
];
const SECRET_KEYS: [&str; 5] = [
    secret_keys::MATRIX_SESSION,
    secret_keys::MATRIX_STORE_PASSPHRASE,
    secret_keys::XMPP_PASSWORD,
    secret_keys::XMPP_TOKEN,
    secret_keys::XMPP_OMEMO_KEY,
];
/// Directories under an account that are caches, not state.
const SKIP_DIRS: [&str; 5] = ["avatars", "stickers", "media", "search", "recordings"];

#[derive(Serialize, Deserialize)]
struct Manifest {
    app: String,
    version: u32,
    accounts: Vec<StoredAccount>,
    /// account id -> secret key -> value.
    secrets: BTreeMap<String, BTreeMap<String, String>>,
    /// What was left out, in words, for whoever restores this.
    notes: Vec<String>,
}

/// What an import brought over, for the user to read.
#[derive(Debug, Default)]
pub struct Summary {
    pub accounts: Vec<String>,
    pub files: usize,
    pub notes: Vec<String>,
}

fn collect(dir: &Path, base: &Path, out: &mut Vec<(String, Vec<u8>)>, notes: &mut Vec<String>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries {
        let path = entry.path;
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if path.is_dir() {
            if SKIP_DIRS.contains(&name.as_str()) {
                continue;
            }
            collect(&path, base, out, notes);
        } else if name.ends_with(".db")
            || name.ends_with(".db-wal")
            || name.ends_with(".db-shm")
            || name.ends_with(".sqlite")
        {
            notes.push(format!(
                "{} was left out: a live database is not safe to copy; \
                 that account will sign in as a new device",
                path.strip_prefix(base).unwrap_or(&path).display()
            ));
        } else if let Ok(bytes) = fs::read(&path)
            && let Ok(rel) = path.strip_prefix(base)
        {
            out.push((rel.to_string_lossy().replace('\\', "/"), bytes));
        }
    }
}

/// The whole backup, sealed with `passphrase`.
pub fn export(storage: &Storage, passphrase: &str) -> Result<Vec<u8>> {
    if passphrase.chars().count() < 8 {
        bail!("the backup passphrase needs at least 8 characters");
    }
    let accounts = storage.load_accounts();
    let mut secrets: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    for account in &accounts {
        let mut mine = BTreeMap::new();
        for key in SECRET_KEYS {
            if let Some(value) = storage.secret(&account.id, key) {
                mine.insert(key.to_owned(), value);
            }
        }
        secrets.insert(account.id.0.clone(), mine);
    }
    let root = storage.root().to_path_buf();
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    let mut notes = Vec::new();
    for name in ROOT_FILES {
        if let Ok(bytes) = fs::read(root.join(name)) {
            files.push((name.to_owned(), bytes));
        }
    }
    for account in &accounts {
        let dir = root.join("accounts").join(&account.id.0);
        collect(&dir, &root, &mut files, &mut notes);
    }
    let manifest = Manifest {
        app: app().slug.to_owned(),
        version: 1,
        accounts,
        secrets,
        notes,
    };
    let manifest = serde_json::to_vec(&manifest)?;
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

fn take<'a>(bytes: &mut &'a [u8], n: usize) -> Result<&'a [u8]> {
    if bytes.len() < n {
        bail!("the backup is damaged");
    }
    let (head, rest) = bytes.split_at(n);
    *bytes = rest;
    Ok(head)
}

/// Restores a Caelum backup into `storage`. Accounts with an id that
/// is already here are replaced. The caller restarts the app (or
/// rebuilds its state) so the restored accounts sign in.
pub fn import(storage: &Storage, file: &[u8], passphrase: &str) -> Result<Summary> {
    let sealed = file
        .strip_prefix(MAGIC)
        .ok_or_else(|| anyhow!("that is not a Caelum backup"))?;
    let sealer = PassphraseSealer::of(sealed, passphrase)?
        .ok_or_else(|| anyhow!("wrong passphrase, or the backup is damaged"))?;
    let plain = sealer.open(sealed)?;
    let mut rest = &plain[..];
    let manifest_len = u32::from_be_bytes(take(&mut rest, 4)?.try_into()?) as usize;
    let manifest: Manifest = serde_json::from_slice(take(&mut rest, manifest_len)?)?;
    if manifest.version != 1 {
        bail!("backup version {} is not understood", manifest.version);
    }
    let count = u32::from_be_bytes(take(&mut rest, 4)?.try_into()?) as usize;
    let root = storage.root().to_path_buf();
    let mut summary = Summary {
        notes: manifest.notes.clone(),
        ..Summary::default()
    };
    for _ in 0..count {
        let path_len = u16::from_be_bytes(take(&mut rest, 2)?.try_into()?) as usize;
        let path = String::from_utf8_lossy(take(&mut rest, path_len)?).into_owned();
        let len = u64::from_be_bytes(take(&mut rest, 8)?.try_into()?) as usize;
        let bytes = take(&mut rest, len)?;
        // Nothing outside the storage root, whatever the file says.
        if path.contains("..") || path.starts_with('/') || path == "accounts.json" {
            continue;
        }
        let to = root.join(&path);
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&to, bytes)?;
        summary.files += 1;
    }
    for account in &manifest.accounts {
        storage.save_account(account.clone())?;
        if let Some(mine) = manifest.secrets.get(&account.id.0) {
            for (key, value) in mine {
                storage.set_secret(&account.id, key, value)?;
            }
        }
        summary.accounts.push(account.user_id.clone());
    }
    Ok(summary)
}

/// Whether `file` looks like a Conversations/Cheogram backup.
pub fn is_ceb(file: &[u8]) -> bool {
    file.len() > 4 && matches!(u32::from_be_bytes(file[..4].try_into().unwrap()), 1 | 2)
}

struct Ceb {
    app: String,
    jid: String,
    rows: Vec<(String, BTreeMap<String, Option<String>>)>,
}

fn read_utf(bytes: &mut &[u8]) -> Result<String> {
    let len = u16::from_be_bytes(take(bytes, 2)?.try_into()?) as usize;
    Ok(String::from_utf8_lossy(take(bytes, len)?).into_owned())
}

fn pbkdf2_sha1(password: &[u8], salt: &[u8], iterations: u32, out: &mut [u8]) {
    for (block, chunk) in (1u32..).zip(out.chunks_mut(20)) {
        let mut mac = hmac_sha1(password, &[salt, &block.to_be_bytes()].concat());
        let mut acc = mac;
        for _ in 1..iterations {
            mac = hmac_sha1(password, &mac);
            for (a, m) in acc.iter_mut().zip(mac) {
                *a ^= m;
            }
        }
        chunk.copy_from_slice(&acc[..chunk.len()]);
    }
    fn hmac_sha1(key: &[u8], msg: &[u8]) -> [u8; 20] {
        use sha1::{Digest as _, Sha1};
        let mut key_block = [0u8; 64];
        if key.len() > 64 {
            key_block[..20].copy_from_slice(&Sha1::digest(key));
        } else {
            key_block[..key.len()].copy_from_slice(key);
        }
        let inner: Vec<u8> = key_block.iter().map(|b| b ^ 0x36).collect();
        let outer: Vec<u8> = key_block.iter().map(|b| b ^ 0x5c).collect();
        let mut h = Sha1::new();
        h.update(&inner);
        h.update(msg);
        let inner_hash = h.finalize();
        let mut h = Sha1::new();
        h.update(&outer);
        h.update(inner_hash);
        h.finalize().into()
    }
}

fn open_ceb(file: &[u8], password: &str) -> Result<Ceb> {
    use aes_gcm::Aes128Gcm;
    use aes_gcm::aead::array::Array;
    use aes_gcm::aead::{Aead as _, KeyInit as _};
    let mut rest = file;
    let version = u32::from_be_bytes(take(&mut rest, 4)?.try_into()?);
    if version != 2 {
        bail!(
            "Conversations backup version {version} is not read; \
             export a new backup from a current Conversations or Cheogram"
        );
    }
    let app_name = read_utf(&mut rest)?;
    let jid = read_utf(&mut rest)?;
    take(&mut rest, 8)?; // timestamp, milliseconds
    let iv: [u8; 12] = take(&mut rest, 12)?.try_into()?;
    let salt = take(&mut rest, 16)?.to_vec();
    let mut key = [0u8; 16];
    pbkdf2_sha1(password.as_bytes(), &salt, 1024, &mut key);
    let plain = Aes128Gcm::new((&key).into())
        .decrypt(&Array::from(iv), rest)
        .map_err(|_| anyhow!("wrong password for that backup, or the file is damaged"))?;
    let mut inflated = Vec::new();
    flate2::read::GzDecoder::new(&plain[..])
        .take(256 * 1024 * 1024)
        .read_to_end(&mut inflated)?;
    #[derive(Deserialize)]
    struct Row {
        table: String,
        values: BTreeMap<String, Option<String>>,
    }
    let rows: Vec<Row> = serde_json::from_slice(&inflated)
        .map_err(|e| anyhow!("the backup's contents are not understood: {e}"))?;
    Ok(Ceb {
        app: app_name,
        jid,
        rows: rows.into_iter().map(|r| (r.table, r.values)).collect(),
    })
}

/// Imports a Conversations/Cheogram `.ceb`: the account and its
/// password. Its OMEMO device and message history do not come over
/// yet; the summary says so, with counts of what was in the file.
pub fn import_ceb(storage: &Storage, file: &[u8], password: &str) -> Result<Summary> {
    let ceb = open_ceb(file, password)?;
    let account_row = ceb
        .rows
        .iter()
        .find(|(table, _)| table == "accounts")
        .map(|(_, values)| values);
    let jid = account_row
        .and_then(|v| v.get("jid").cloned().flatten())
        .unwrap_or_else(|| ceb.jid.clone());
    let account_password = account_row
        .and_then(|v| v.get("password").cloned().flatten())
        .unwrap_or_else(|| password.to_owned());
    if storage
        .load_accounts()
        .iter()
        .any(|a| a.user_id == jid && a.protocol == Protocol::Xmpp)
    {
        bail!("{jid} is already signed in here");
    }
    let id = AccountId::generate(Protocol::Xmpp);
    storage.save_account(StoredAccount {
        id: id.clone(),
        protocol: Protocol::Xmpp,
        user_id: jid.clone(),
        server: String::new(),
    })?;
    storage.set_secret(&id, secret_keys::XMPP_PASSWORD, &account_password)?;
    let count = |table: &str| ceb.rows.iter().filter(|(t, _)| t == table).count();
    Ok(Summary {
        accounts: vec![jid],
        files: 0,
        notes: vec![format!(
            "from {}: {} conversations, {} messages and {} OMEMO identities \
                 were in the backup; the account and password came over, the \
                 history and OMEMO device do not yet",
            ceb.app,
            count("conversations"),
            count("messages"),
            count("identities"),
        )],
    })
}

/// Imports whichever backup `file` is, by its shape.
pub fn import_any(storage: &Storage, file: &[u8], passphrase: &str) -> Result<Summary> {
    if file.starts_with(MAGIC) {
        import(storage, file, passphrase)
    } else if is_ceb(file) {
        import_ceb(storage, file, passphrase)
    } else {
        bail!("that file is neither a Caelum backup nor a Conversations/Cheogram backup")
    }
}

pub fn suggested_name() -> String {
    format!("{}-backup.caelum-backup", app().slug)
}

pub fn staging_path(storage: &Storage) -> PathBuf {
    storage.root().join("saving").join(suggested_name())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fresh_storage() -> (tempfile::TempDir, Storage) {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage::new(dir.path(), false).unwrap();
        (dir, storage)
    }

    #[test]
    fn a_backup_round_trips_accounts_secrets_and_config() {
        let (_dir, storage) = fresh_storage();
        let id = AccountId::generate(Protocol::Xmpp);
        storage
            .save_account(StoredAccount {
                id: id.clone(),
                protocol: app().protocol,
                user_id: "vel@example.org".into(),
                server: String::new(),
            })
            .unwrap();
        storage
            .set_secret(&id, secret_keys::XMPP_PASSWORD, "hunter2")
            .unwrap();
        fs::write(storage.root().join("display.json"), b"{}").unwrap();
        let account_dir = storage.account_dir(&id).unwrap();
        fs::write(account_dir.join("xmpp-rooms.json"), b"[]").unwrap();

        let file = export(&storage, "correct horse").unwrap();
        assert!(export(&storage, "short").is_err());

        let (_dir2, restored) = fresh_storage();
        assert!(import(&restored, &file, "wrong passphrase").is_err());
        let summary = import(&restored, &file, "correct horse").unwrap();
        assert_eq!(summary.accounts, ["vel@example.org"]);
        assert_eq!(
            restored.secret(&id, secret_keys::XMPP_PASSWORD).as_deref(),
            Some("hunter2")
        );
        assert!(
            restored
                .root()
                .join("accounts")
                .join(&id.0)
                .join("xmpp-rooms.json")
                .is_file()
        );
    }

    #[test]
    fn a_ceb_opens_with_the_account_password() {
        use aes_gcm::Aes128Gcm;
        use aes_gcm::aead::array::Array;
        use aes_gcm::aead::{Aead as _, KeyInit as _};
        use std::io::Write as _;
        // A .ceb as Conversations writes it, version 2.
        let rows = serde_json::json!([
            {"table":"accounts","values":{"jid":"vel@example.org","password":"hunter2"}},
            {"table":"conversations","values":{"contactJid":"a@example.org"}},
            {"table":"identities","values":{"name":"a@example.org"}}
        ]);
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz.write_all(rows.to_string().as_bytes()).unwrap();
        let plain = gz.finish().unwrap();
        let salt = [7u8; 16];
        let iv = [3u8; 12];
        let mut key = [0u8; 16];
        pbkdf2_sha1(b"hunter2", &salt, 1024, &mut key);
        let sealed = Aes128Gcm::new((&key).into())
            .encrypt(&Array::from(iv), &plain[..])
            .unwrap();
        let mut file = Vec::new();
        file.extend(2u32.to_be_bytes());
        for s in ["Conversations", "vel@example.org"] {
            file.extend((s.len() as u16).to_be_bytes());
            file.extend(s.as_bytes());
        }
        file.extend(1_700_000_000_000i64.to_be_bytes());
        file.extend(iv);
        file.extend(salt);
        file.extend(sealed);

        let (_dir, storage) = fresh_storage();
        assert!(import_any(&storage, &file, "wrong").is_err());
        let summary = import_any(&storage, &file, "hunter2").unwrap();
        assert_eq!(summary.accounts, ["vel@example.org"]);
        // load_accounts filters to this app's protocol; the .ceb
        // account is XMPP whichever app the test runs as.
        let accounts: Vec<StoredAccount> =
            serde_json::from_slice(&fs::read(storage.root().join("accounts.json")).unwrap())
                .unwrap();
        let account = &accounts[0];
        assert_eq!(
            storage
                .secret(&account.id, secret_keys::XMPP_PASSWORD)
                .as_deref(),
            Some("hunter2")
        );
    }
}
