// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Keeps the window out of screenshots and recordings of the screen. Windows
//! and macOS let an app ask for that; neither X11 nor Wayland does.

use caelum_ui::Protection;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

pub fn protect(protection: Protection, window: &gpui::Window) -> Result<(), String> {
    let handle = HasWindowHandle::window_handle(window)
        .map_err(|e| e.to_string())?
        .as_raw();
    set(handle, protection.screenshots)
}

#[cfg(windows)]
fn set(handle: RawWindowHandle, hidden: bool) -> Result<(), String> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE, WDA_MONITOR, WDA_NONE,
    };

    let RawWindowHandle::Win32(handle) = handle else {
        return Err("this window has no handle".to_owned());
    };
    let window = HWND(handle.hwnd.get() as *mut _);
    // SAFETY: the handle is that of a window of this process, which GPUI
    // keeps open while it lends it.
    unsafe {
        if !hidden {
            return SetWindowDisplayAffinity(window, WDA_NONE).map_err(|e| e.to_string());
        }
        // Before version 2004 of Windows 10 it can only be black there.
        SetWindowDisplayAffinity(window, WDA_EXCLUDEFROMCAPTURE)
            .or_else(|_| SetWindowDisplayAffinity(window, WDA_MONITOR))
            .map_err(|e| e.to_string())
    }
}

#[cfg(target_os = "macos")]
fn set(handle: RawWindowHandle, hidden: bool) -> Result<(), String> {
    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;

    /// `NSWindowSharingNone` and `NSWindowSharingReadOnly`, the usual one.
    const NONE: usize = 0;
    const READ_ONLY: usize = 1;

    let RawWindowHandle::AppKit(handle) = handle else {
        return Err("this window has no view".to_owned());
    };
    // SAFETY: the pointer is that of an `NSView` GPUI keeps while it lends
    // it, on the main thread, where GPUI runs. `window` returns an `NSWindow`
    // or nil, whose `sharingType` is an `NSUInteger`.
    unsafe {
        let view = handle.ns_view.cast::<AnyObject>().as_ref();
        let window: Option<Retained<AnyObject>> = msg_send![view, window];
        let window = window.ok_or("the view is in no window")?;
        let _: () = msg_send![&*window, setSharingType: if hidden { NONE } else { READ_ONLY }];
    }
    Ok(())
}
