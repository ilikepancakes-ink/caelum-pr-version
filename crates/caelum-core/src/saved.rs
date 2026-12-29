// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! What is kept in small JSON files: settings, lists, and where an earlier
//! run left off.
//!
//! A file that holds something else than what is asked for, say after a disk
//! error or from a newer version, is moved aside rather than taken for an
//! empty one, which the next [`save`] would then replace for good.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::fs;

/// Where a file that cannot be understood is moved, next to where it was.
/// Only the latest is kept.
fn aside(path: &Path) -> PathBuf {
    let mut aside = OsString::from(path.as_os_str());
    aside.push(".damaged");
    aside.into()
}

/// Reads what was saved at `path`: `None` if nothing was. The error is of the
/// kind [`io::ErrorKind::InvalidData`] when the file was moved aside. After
/// any other, it is still where it was.
pub fn read<T: DeserializeOwned>(path: &Path) -> io::Result<Option<T>> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    serde_json::from_slice(&bytes).map(Some).map_err(|damage| {
        let aside = aside(path);
        match fs::rename(path, &aside) {
            Ok(()) => io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{damage}; moved it to {}", aside.display()),
            ),
            Err(e) => io::Error::new(e.kind(), format!("{damage}; cannot move it aside: {e}")),
        }
    })
}

/// [`read`], for what the app does well enough without: failures are only
/// logged.
pub fn load<T: DeserializeOwned>(path: &Path) -> Option<T> {
    read(path).unwrap_or_else(|e| {
        log::error!("cannot read {}: {e}", path.display());
        None
    })
}

/// Saves `value` at `path`, which holds either all of the old or all of the
/// new value at any time.
pub fn save<T: Serialize + ?Sized>(path: &Path, value: &T) -> io::Result<()> {
    fs::write_atomic(path, &serde_json::to_vec(value)?)
}

/// Removes what was saved at `path`, and what was moved aside from there.
pub fn forget(path: &Path) -> io::Result<()> {
    forget_damaged(path)?;
    remove(path)
}

/// Removes only what was moved aside from `path`.
pub fn forget_damaged(path: &Path) -> io::Result<()> {
    remove(&aside(path))
}

fn remove(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_saved_is_read_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("list.json");
        assert_eq!(read::<Vec<u32>>(&path).unwrap(), None);
        save(&path, &[1, 2]).unwrap();
        save(&path, &[3]).unwrap();
        assert_eq!(read(&path).unwrap(), Some(vec![3]));
        // Nothing else is left of writing it.
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        forget(&path).unwrap();
        forget(&path).unwrap();
        assert_eq!(read::<Vec<u32>>(&path).unwrap(), None);
    }

    #[test]
    fn a_damaged_file_is_not_lost() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("list.json");
        let damaged = dir.path().join("list.json.damaged");
        for half in ["[1, 2", "{}"] {
            std::fs::write(&path, half).unwrap();
            let error = read::<Vec<u32>>(&path).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidData);
            assert_eq!(std::fs::read_to_string(&damaged).unwrap(), half);
        }
        // It starts over, and what is saved next leaves the damaged one.
        assert_eq!(load::<Vec<u32>>(&path), None);
        save(&path, &[1]).unwrap();
        assert_eq!(load(&path), Some(vec![1]));
        assert!(damaged.exists());
        forget_damaged(&path).unwrap();
        assert!(path.exists() && !damaged.exists());
    }

    #[test]
    fn a_file_that_cannot_be_read_stays() {
        let dir = tempfile::tempdir().unwrap();
        // Reading a folder fails, for another reason than that it is absent.
        let path = dir.path().join("list.json");
        std::fs::create_dir(&path).unwrap();
        let error = read::<Vec<u32>>(&path).unwrap_err();
        assert_ne!(error.kind(), io::ErrorKind::InvalidData);
        assert_eq!(load::<Vec<u32>>(&path), None);
        assert!(path.exists());
    }
}
