// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! What the device the app runs on can do.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui::Context;

use super::ChatState;

/// What the platform offers the backends (see [`ChatState::on_device`]).
pub(super) struct Device {
    /// It scans QR codes.
    pub can_scan_qr: Arc<AtomicBool>,
    /// Follows where the device goes, if the platform can.
    pub follow_location: Option<caelum_core::LocationFollower>,
    /// Finds out what a video looks like, if the platform can.
    pub read_still: Option<caelum_core::StillReader>,
    /// Finds out whether there is a camera now, where that may change.
    camera_check: Option<crate::CameraCheck>,
    /// It is finding out.
    camera_asked: bool,
}

impl Device {
    pub fn new(
        can_scan_qr: bool,
        follow_location: Option<caelum_core::LocationFollower>,
        read_still: Option<caelum_core::StillReader>,
    ) -> Self {
        Self {
            can_scan_qr: Arc::new(can_scan_qr.into()),
            follow_location,
            read_still,
            camera_check: None,
            camera_asked: false,
        }
    }
}

impl ChatState {
    /// Whether there is a camera to scan QR codes with.
    pub(crate) fn can_scan_qr(&self) -> bool {
        self.device.can_scan_qr.load(Ordering::Relaxed)
    }

    /// Has [`Self::look_for_camera`] ask `check`, and does.
    pub(crate) fn follow_camera(&mut self, check: crate::CameraCheck, cx: &mut Context<Self>) {
        self.device.camera_check = Some(check);
        self.look_for_camera(cx);
    }

    /// Finds out whether a camera came or went.
    pub(crate) fn look_for_camera(&mut self, cx: &mut Context<Self>) {
        let Some(check) = self
            .device
            .camera_check
            .clone()
            .filter(|_| !self.device.camera_asked)
        else {
            return;
        };
        self.device.camera_asked = true;
        let asked = cx.background_executor().spawn(async move { check() });
        cx.spawn(async move |this, cx| {
            let there = asked.await;
            let _ = this.update(cx, |chat, cx| {
                chat.device.camera_asked = false;
                if chat.device.can_scan_qr.swap(there, Ordering::Relaxed) != there {
                    cx.notify();
                }
            });
        })
        .detach();
    }
}
