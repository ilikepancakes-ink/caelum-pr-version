// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! What the user asks of the homeserver, which can take long to answer.
//!
//! The session's loop reads the sync, the commands and all else there is, so
//! nothing in it may wait for the server. A command that changes something
//! there becomes an errand instead: a future made of a [`Server`], which has
//! no part of the session's state. [`Errands`] runs them one after the other,
//! as one may build on another, such as saving settings and then reading
//! them. What the session has to know of it comes back as [`News`].

use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use anyhow::{Result, anyhow};
use caelum_core::rt::{self, BoxedFuture, JoinHandle, MaybeSend};
use caelum_core::{AccountEvent, ConversationId, EventSink};
use futures_util::FutureExt as _;
use matrix_sdk::notification_settings::NotificationSettings;
use matrix_sdk::ruma::OwnedRoomId;
use matrix_sdk::{Client, Room};
use matrix_sdk_ui::spaces::SpaceService;
use tokio::sync::mpsc;

use crate::joining::Joining;
use crate::{Session, addresses, manage, networks, notify, people};

/// What it takes to ask the server for something.
#[derive(Clone)]
pub(crate) struct Server {
    pub client: Client,
    pub events: EventSink,
    /// The push rules, read for each room's notification level.
    pub notify_settings: NotificationSettings,
    /// The spaces the user joined, and the rooms in them.
    pub spaces: Arc<SpaceService>,
    /// The server said that the user is none of its administrators.
    pub no_admin: Arc<AtomicBool>,
    /// The rooms the user is on the way into.
    pub joining: Joining,
    /// The address being linked to the account.
    pub adding_address: addresses::AddingAddress,
    /// The room directory the user browses.
    pub directory: manage::DirectoryShown,
    /// The networks that the homeserver is bridged to, once asked.
    pub networks: networks::Known,
    /// What the user says about themselves.
    pub own: people::Own,
    news: mpsc::UnboundedSender<News>,
}

/// What an errand did that the session has to know.
#[derive(Debug)]
pub(crate) enum News {
    /// Something the user asked for failed. Where they asked for a
    /// conversation ([`caelum_core::BackendCommand::asks_for_conversation`]),
    /// something waits for that one.
    Failed {
        error: anyhow::Error,
        asked_for_conversation: bool,
    },
    /// The user is in a room now.
    Joined(ConversationId),
    /// The user asked to be let into a room.
    Knocked(ConversationId),
    /// The user left a conversation.
    Left(ConversationId),
    /// Whether a room is in the server's directory.
    Published(OwnedRoomId, bool),
    /// The room version the server makes new rooms with.
    DefaultRoomVersion(String),
    /// A space lists its rooms in another way.
    SpaceChanged(ConversationId),
    /// The time zone that this device put in the user's profile, or took out.
    SharedTimeZone(Option<String>),
    /// An account that was locked answers again.
    Unlocked,
}

impl Server {
    /// Returned with it is where its news arrives.
    pub fn new(
        client: Client,
        events: EventSink,
        notify_settings: NotificationSettings,
        spaces: Arc<SpaceService>,
    ) -> (Self, mpsc::UnboundedReceiver<News>) {
        let (news, arriving) = mpsc::unbounded_channel();
        let server = Self {
            client,
            events,
            notify_settings,
            spaces,
            no_admin: Arc::default(),
            joining: Joining::default(),
            adding_address: Default::default(),
            directory: Default::default(),
            networks: Default::default(),
            own: Default::default(),
            news,
        };
        (server, arriving)
    }

    pub fn room(&self, id: &ConversationId) -> Result<Room> {
        let room_id = OwnedRoomId::try_from(id.0.as_str())?;
        self.client
            .get_room(&room_id)
            .ok_or_else(|| anyhow!("unknown room {room_id}"))
    }

    /// Tells the UI what notifies the user where a room does not say.
    pub async fn send_notify_defaults(&self) {
        let Some(own) = self.client.user_id() else {
            return;
        };
        let defaults = notify::defaults(&self.notify_settings, own).await;
        self.events.send(AccountEvent::NotifyDefaults(defaults));
    }

    /// Runs an errand and tells the session if it fails.
    fn reports<F>(
        &self,
        errand: F,
        asked_for_conversation: bool,
    ) -> impl Future<Output = ()> + use<F>
    where
        F: Future<Output = Result<()>>,
    {
        let server = self.clone();
        async move {
            if let Err(error) = errand.await {
                server.tell(News::Failed {
                    error,
                    asked_for_conversation,
                });
            }
        }
    }

    /// Tells the session, unless it ended.
    pub fn tell(&self, news: News) {
        if let Err(mpsc::error::SendError(news)) = self.news.send(news) {
            log::info!("too late for the session: {news:?}");
        }
    }
}

/// The errands of a session, which run in the order they came in.
pub(crate) struct Errands {
    /// `None` once no more are taken.
    queue: Option<mpsc::UnboundedSender<BoxedFuture<()>>>,
    task: JoinHandle<()>,
}

impl Errands {
    /// How long a session that ends waits for what the user asked for.
    const LAST: Duration = Duration::from_secs(5);

    pub fn start(events: EventSink) -> Self {
        let (queue, mut errands) = mpsc::unbounded_channel::<BoxedFuture<()>>();
        let task = rt::spawn(async move {
            while let Some(errand) = errands.recv().await {
                // One that panics takes no others with it. The panic is
                // logged where it happens.
                if AssertUnwindSafe(errand).catch_unwind().await.is_err() {
                    events.error(
                        "Something went wrong in Anemo, and what you asked for was not done.",
                    );
                }
            }
        });
        Self {
            queue: Some(queue),
            task,
        }
    }

    /// Runs `errand` once those before it are done.
    pub fn add(&self, errand: impl Future<Output = ()> + MaybeSend + 'static) {
        if let Some(queue) = &self.queue {
            // The task ends only once this is gone.
            let _ = queue.send(Box::pin(errand));
        }
    }

    /// Waits for the errands to be done, but not for long.
    pub async fn finish(&mut self) {
        self.queue = None;
        if rt::time::timeout(Self::LAST, &mut self.task).await.is_err() {
            log::warn!("the session ends before all the user asked for is done");
            self.stop();
        }
    }

    /// Drops what is not done yet.
    pub fn stop(&mut self) {
        self.queue = None;
        self.task.abort();
    }
}

impl Session {
    /// Has something done that the user asked for, after what they asked for
    /// before. They are told if it fails.
    pub(crate) fn errand<F>(&self, errand: impl FnOnce(Server) -> F)
    where
        F: Future<Output = Result<()>> + MaybeSend + 'static,
    {
        self.errands
            .add(self.server.reports(errand(self.server.clone()), false));
    }

    /// As [`Self::errand`], for what
    /// [asks for a conversation](caelum_core::BackendCommand::asks_for_conversation).
    pub(crate) fn errand_for_conversation<F>(&self, errand: impl FnOnce(Server) -> F)
    where
        F: Future<Output = Result<()>> + MaybeSend + 'static,
    {
        self.errands
            .add(self.server.reports(errand(self.server.clone()), true));
    }

    /// As [`Self::errand`], for the pages of a room directory.
    pub(crate) fn browse<F>(&self, errand: impl FnOnce(Server) -> F)
    where
        F: Future<Output = Result<()>> + MaybeSend + 'static,
    {
        self.browsing
            .add(self.server.reports(errand(self.server.clone()), false));
    }

    /// As [`Self::errand`], at once: for what has nothing to do with
    /// anything else the user asks for.
    pub(crate) fn beside<F>(&self, errand: impl FnOnce(Server) -> F)
    where
        F: Future<Output = Result<()>> + MaybeSend + 'static,
    {
        rt::spawn(self.server.reports(errand(self.server.clone()), false));
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    fn events() -> EventSink {
        let (tx, _) = async_channel::unbounded();
        EventSink::new(caelum_core::AccountId("mx-1".into()), tx)
    }

    #[tokio::test(start_paused = true)]
    async fn errands_run_in_order_and_finish() {
        let mut errands = Errands::start(events());
        let done = Arc::new(Mutex::new(Vec::new()));
        for (number, takes) in [(1, 300), (2, 0), (3, 20)] {
            let done = done.clone();
            errands.add(async move {
                rt::time::sleep(Duration::from_millis(takes)).await;
                done.lock().unwrap().push(number);
            });
        }
        // Whoever adds them goes on meanwhile.
        assert!(done.lock().unwrap().is_empty());
        errands.finish().await;
        assert_eq!(*done.lock().unwrap(), [1, 2, 3]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_session_ends_without_an_answer() {
        let mut errands = Errands::start(events());
        errands.add(std::future::pending());
        let started = rt::time::Instant::now();
        errands.finish().await;
        assert_eq!(started.elapsed(), Errands::LAST);
    }
}
