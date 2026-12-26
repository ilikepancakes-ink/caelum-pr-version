// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! One running app per data directory. Two would sign in to each account
//! twice with the same XMPP resource and push each other off the server
//! every second, and would write the same stores at once.
//!
//! The first instance holds a lock on a file in the data directory. On Unix
//! it also listens on a socket there, on Windows for an event named after it,
//! through which a later launch asks it to show its window before exiting,
//! and passes on the link it was launched with.

use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::path::Path;

const LOCK_FILE: &str = "instance.lock";
#[cfg(unix)]
const SOCKET_FILE: &str = "instance.sock";
/// What a later launch writes to the socket: this, or [`OPEN`] and a link.
#[cfg(unix)]
const SHOW: &str = "show\n";
#[cfg(unix)]
const OPEN: &str = "open ";
/// Where a later launch leaves its link before it signals the event.
#[cfg(windows)]
const LINK_FILE: &str = "instance.link";
/// Longer than any link worth following, in bytes.
const LONGEST_LINK: u64 = 8 * 1024;

/// What a later launch asks for: to show the window, and to open a link if
/// it was launched with one.
pub type Asked = Option<String>;

/// Whether this process may run.
pub enum Instance {
    /// This is the only instance. Keep it for as long as the app runs.
    First(Guard),
    /// Another instance runs on this data directory and was asked to show
    /// its window.
    Running,
}

/// Holds the lock.
pub struct Guard {
    _lock: Option<File>,
}

/// Claims the data directory at `root`, or asks the instance that holds it
/// to show its window and open `link`. What later launches ask of this one
/// goes to `asked`. When locking is impossible this process runs anyway.
pub fn claim(root: &Path, link: Option<&str>, asked: async_channel::Sender<Asked>) -> Instance {
    let lock = match OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(root.join(LOCK_FILE))
    {
        Ok(file) => file,
        Err(e) => {
            log::warn!("cannot open the instance lock: {e}");
            return Instance::First(Guard { _lock: None });
        }
    };
    match lock.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => {
            if let Err(e) = ask_to_show(root, link) {
                log::warn!("cannot reach the running instance: {e}");
            }
            return Instance::Running;
        }
        Err(TryLockError::Error(e)) => {
            log::warn!("cannot lock the data directory: {e}");
            return Instance::First(Guard { _lock: None });
        }
    }
    if let Err(e) = listen(root, asked) {
        log::warn!("later launches cannot show this window: {e}");
    }
    Instance::First(Guard { _lock: Some(lock) })
}

#[cfg(unix)]
fn ask_to_show(root: &Path, link: Option<&str>) -> io::Result<()> {
    use std::io::Write as _;
    let ask = match link {
        Some(link) => format!("{OPEN}{link}\n"),
        None => SHOW.to_owned(),
    };
    std::os::unix::net::UnixStream::connect(root.join(SOCKET_FILE))?.write_all(ask.as_bytes())
}

/// What a later launch wrote to the socket, if it is one of this app.
#[cfg(unix)]
fn read_ask(written: &[u8]) -> Option<Asked> {
    let written = std::str::from_utf8(written).ok()?;
    if written == SHOW {
        return Some(None);
    }
    let link = written.strip_prefix(OPEN)?.strip_suffix('\n')?;
    Some(Some(link.to_owned()))
}

/// The event's name: every data directory has its own, in this user's
/// session.
#[cfg(windows)]
fn event_name(root: &Path) -> windows::core::HSTRING {
    use std::hash::{Hash as _, Hasher as _};
    let root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_owned());
    let mut hasher = std::hash::DefaultHasher::new();
    root.hash(&mut hasher);
    format!(
        r"Local\{}.show.{:016x}",
        caelum_core::app().id,
        hasher.finish()
    )
    .into()
}

#[cfg(windows)]
fn ask_to_show(root: &Path, link: Option<&str>) -> io::Result<()> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{EVENT_MODIFY_STATE, OpenEventW, SetEvent};
    use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};

    if let Some(link) = link {
        std::fs::write(root.join(LINK_FILE), link)?;
    }
    // SAFETY: the handle is this function's, and closed once.
    unsafe {
        // The user started this process, which may so let the other one come
        // to the front.
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        let event = OpenEventW(EVENT_MODIFY_STATE, false, &event_name(root))?;
        let set = SetEvent(event);
        let _ = CloseHandle(event);
        Ok(set?)
    }
}

#[cfg(not(any(unix, windows)))]
fn ask_to_show(_root: &Path, _link: Option<&str>) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "not on this platform",
    ))
}

/// Answers later launches from a thread of its own. Only the lock holder
/// gets here, so a socket left there was left by a run that ended.
#[cfg(unix)]
fn listen(root: &Path, asks: async_channel::Sender<Asked>) -> io::Result<()> {
    use std::io::Read as _;
    use std::os::unix::net::UnixListener;

    let path = root.join(SOCKET_FILE);
    match std::fs::remove_file(&path) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let listener = UnixListener::bind(&path)?;
    std::thread::Builder::new()
        .name("caelum-instance".into())
        .spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                let mut written = Vec::new();
                // A launch writes a few bytes and closes; don't let a stuck
                // one hold the thread.
                let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(1)));
                let _ = (&stream).take(LONGEST_LINK).read_to_end(&mut written);
                if let Some(asked) = read_ask(&written)
                    && asks.send_blocking(asked).is_err()
                {
                    return;
                }
            }
        })?;
    Ok(())
}

/// Answers later launches from a thread of its own.
#[cfg(windows)]
fn listen(root: &Path, asks: async_channel::Sender<Asked>) -> io::Result<()> {
    use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::{CreateEventW, INFINITE, WaitForSingleObject};

    let left = root.join(LINK_FILE);
    // One left while nothing ran to take it.
    let _ = std::fs::remove_file(&left);
    // SAFETY: the handle stays open, for the thread, until the process ends.
    let event = unsafe { CreateEventW(None, false, false, &event_name(root))? }.0 as usize;
    std::thread::Builder::new()
        .name("caelum-instance".into())
        .spawn(move || {
            let event = HANDLE(event as *mut std::ffi::c_void);
            // SAFETY: as above.
            while unsafe { WaitForSingleObject(event, INFINITE) } == WAIT_OBJECT_0 {
                let small = std::fs::metadata(&left).is_ok_and(|m| m.len() <= LONGEST_LINK);
                let link = small.then(|| std::fs::read_to_string(&left).ok()).flatten();
                let _ = std::fs::remove_file(&left);
                if asks.send_blocking(link).is_err() {
                    return;
                }
            }
        })?;
    Ok(())
}

#[cfg(not(any(unix, windows)))]
fn listen(_root: &Path, _asks: async_channel::Sender<Asked>) -> io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_claim_asks_the_first_to_show_and_passes_its_link_on() {
        let root = std::env::temp_dir().join(format!("caelum-instance-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let (asks, asked) = async_channel::unbounded();
        let claim = |link| claim(&root, link, asks.clone());
        let Instance::First(guard) = claim(None) else {
            panic!("the first claim must win");
        };
        for link in [None, Some("matrix:u/ann:example.org")] {
            assert!(matches!(claim(link), Instance::Running));
            #[cfg(any(unix, windows))]
            assert_eq!(asked.recv_blocking(), Ok(link.map(str::to_owned)));
        }
        drop(guard);
        // Once the first ends, a new launch runs. Another test in this
        // process may have forked to spawn a process while the lock was
        // open; the child keeps the lock until it execs, so allow a moment.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
        while !matches!(claim(None), Instance::First(_)) {
            assert!(
                std::time::Instant::now() < deadline,
                "the lock outlived the first instance"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        std::fs::remove_dir_all(&root).unwrap();
    }
}
