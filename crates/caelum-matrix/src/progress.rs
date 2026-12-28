// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Tells the UI how far the files of messages on their way out have come.

use std::collections::HashMap;
use std::sync::Arc;

use caelum_core::{ConversationId, EventSink, MediaEvent, Pace, file_id};
use matrix_sdk::ruma::OwnedMxcUri;
use matrix_sdk_ui::eyeball_im::{Vector, VectorDiff};
use matrix_sdk_ui::timeline::{EventSendState, MediaUploadProgress, TimelineItem};

/// How many bytes, or parts, of how many are with the server.
pub(crate) type Share = (u64, u64);

/// Follows the uploads of a timeline.
pub(crate) struct Progress {
    events: EventSink,
    conversation: ConversationId,
    pace: Pace,
}

impl Progress {
    pub(crate) fn new(events: EventSink, conversation: ConversationId) -> Self {
        Self {
            events,
            conversation,
            pace: Pace::default(),
        }
    }

    /// Tells what `diffs` say of the files that the SDK uploads. Returns
    /// whether they say nothing else: there are many of these, and the
    /// messages still show as they did.
    pub(crate) fn took(
        &mut self,
        diffs: &[VectorDiff<Arc<TimelineItem>>],
        items: &Vector<Arc<TimelineItem>>,
    ) -> bool {
        let Some(sent) = alone(diffs, items) else {
            return false;
        };
        if self.pace.is_due() {
            for (message_id, share) in sent {
                self.tell(message_id, share);
            }
        }
        true
    }

    /// Tells how far the files that go after their messages have come.
    pub(crate) fn follow(
        &self,
        files: &HashMap<OwnedMxcUri, Share>,
        items: &Vector<Arc<TimelineItem>>,
    ) {
        if files.is_empty() {
            return;
        }
        for item in items {
            let share = item
                .as_event()
                .and_then(|event| event.content().as_message())
                .and_then(|message| crate::uploads::file_of(message.msgtype()))
                .and_then(|uri| files.get(uri));
            if let Some(share) = share {
                self.tell(item.unique_id().0.clone(), *share);
            }
        }
    }

    fn tell(&self, message_id: String, (sent, total): Share) {
        self.events.send(MediaEvent::UploadProgress {
            conversation: self.conversation.clone(),
            message_id,
            sent,
            total,
        });
    }
}

/// How far the files of which messages have come, if `diffs` change nothing
/// but that in `items`.
fn alone(
    diffs: &[VectorDiff<Arc<TimelineItem>>],
    items: &Vector<Arc<TimelineItem>>,
) -> Option<Vec<(String, Share)>> {
    diffs
        .iter()
        .map(|diff| {
            let VectorDiff::Set { index, value } = diff else {
                return None;
            };
            let before = items.get(*index)?;
            let progress = uploading(value)?.as_ref()?;
            uploading(before)?;
            let id = &value.unique_id().0;
            (before.unique_id().0 == *id)
                .then(|| (file_id(id, progress.index as usize), share(progress)))
        })
        .collect()
}

/// What is known of the upload of a message that is not sent yet.
fn uploading(item: &TimelineItem) -> Option<&Option<MediaUploadProgress>> {
    match item.as_event()?.send_state()? {
        EventSendState::NotSentYet { progress } => Some(progress),
        _ => None,
    }
}

fn share(progress: &MediaUploadProgress) -> Share {
    let progress = progress.progress;
    (progress.current as u64, progress.total as u64)
}
