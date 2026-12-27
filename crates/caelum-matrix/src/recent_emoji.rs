// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The emoji the user picked lately (MSC4356), kept in the account data so
//! that their other devices offer them too.

use std::sync::{Arc, Mutex};

use anyhow::{Context as _, Result};
use caelum_core::{AccountEvent, EventSink};
use futures_util::StreamExt as _;
use matrix_sdk::Client;
use matrix_sdk::ruma::UInt;
use matrix_sdk::ruma::events::GlobalAccountDataEvent;
use matrix_sdk::ruma::events::macros::EventContent;
use matrix_sdk::ruma::events::recent_emoji::{RecentEmoji, RecentEmojiEventContent};
use serde::{Deserialize, Serialize};

use crate::error::SdkResult as _;

/// The same list as Element keeps it, from before the specification had one:
/// what the user starts with where there is no other.
#[derive(Clone, Debug, Default, Deserialize, Serialize, EventContent)]
#[ruma_event(type = "io.element.recent_emoji", kind = GlobalAccountData)]
struct ElementRecentEmojiEventContent {
    /// Each emoji, and how often it was used.
    #[serde(default)]
    recent_emoji: Vec<serde_json::Value>,
}

impl From<ElementRecentEmojiEventContent> for RecentEmojiEventContent {
    fn from(element: ElementRecentEmojiEventContent) -> Self {
        let entries = element.recent_emoji.into_iter().filter_map(|entry| {
            let (emoji, total) = serde_json::from_value::<(String, UInt)>(entry).ok()?;
            let mut recent = RecentEmoji::new(emoji);
            recent.total = total;
            Some(recent)
        });
        Self::new(entries.collect())
    }
}

/// The emoji of the list, the one used last first.
fn emoji(content: RecentEmojiEventContent) -> Vec<String> {
    let entries = content.recent_emoji.into_iter();
    entries.map(|recent| recent.emoji).collect()
}

/// The list this device last heard of.
async fn known(client: &Client) -> Option<RecentEmojiEventContent> {
    let account = client.account();
    let kept = account.account_data::<RecentEmojiEventContent>().await;
    if let Some(kept) = kept.ok().flatten() {
        return kept.deserialize().ok();
    }
    let element = account.account_data::<ElementRecentEmojiEventContent>();
    let element = element.await.ok().flatten()?;
    element.deserialize().ok().map(Into::into)
}

/// Tells the UI which emoji the user picked lately, now and when that
/// changes on any of their devices.
pub(crate) fn follow(client: &Client, events: EventSink) {
    let client = client.clone();
    let changes = client.observe_events::<GlobalAccountDataEvent<RecentEmojiEventContent>, ()>();
    caelum_core::rt::spawn(async move {
        let mut stream = changes.subscribe();
        if let Some(known) = known(&client).await {
            events.send(AccountEvent::RecentEmoji(emoji(known)));
        }
        while let Some((event, ())) = stream.next().await {
            if !events.send(AccountEvent::RecentEmoji(emoji(event.content))) {
                break;
            }
        }
    });
}

/// Puts the emoji the user picks here in the account's list.
#[derive(Clone, Default)]
pub(crate) struct Picked {
    /// Those not in the list yet, the first one picked first.
    waiting: Arc<Mutex<Vec<String>>>,
    /// Held while the list is changed, which replaces all of it.
    changing: Arc<tokio::sync::Mutex<()>>,
}

impl Picked {
    pub(crate) fn add(&self, client: &Client, emoji: String) {
        self.waiting.lock().unwrap().push(emoji);
        let (client, picked) = (client.clone(), self.clone());
        caelum_core::rt::spawn(async move {
            let _changing = picked.changing.lock().await;
            // Those picked during the last change go together.
            let waiting = std::mem::take(&mut *picked.waiting.lock().unwrap());
            if waiting.is_empty() {
                return;
            }
            if let Err(e) = count(&client, &waiting).await {
                log::info!("keeping the recent emoji: {e:#}");
                // They go with the next one.
                picked.waiting.lock().unwrap().splice(..0, waiting);
            }
        });
    }
}

/// Counts one more use of each emoji in the server's list, as another device
/// may have changed that since the last sync.
async fn count(client: &Client, used: &[String]) -> Result<()> {
    let account = client.account();
    let kept = account
        .fetch_account_data_static::<RecentEmojiEventContent>()
        .await
        .into_anyhow()
        .context("asking for them")?;
    let mut content = match kept {
        Some(kept) => kept.deserialize().context("reading them")?,
        None => match account
            .fetch_account_data_static::<ElementRecentEmojiEventContent>()
            .await
            .into_anyhow()
            .context("asking for Element's")?
        {
            Some(element) => element.deserialize().unwrap_or_default().into(),
            None => RecentEmojiEventContent::new(Vec::new()),
        },
    };
    for emoji in used {
        content.increment_emoji_total(emoji);
    }
    account
        .set_account_data(content)
        .await
        .into_anyhow()
        .context("saving them")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elements_list_is_read() {
        let element: ElementRecentEmojiEventContent = serde_json::from_value(serde_json::json!({
            "recent_emoji": [["🎉", 3], ["👍", 7], ["broken"], ["🐢", -1]],
        }))
        .unwrap();
        let mut content = RecentEmojiEventContent::from(element);
        content.increment_emoji_total("👍");
        assert_eq!(content.recent_emoji[0].total, UInt::from(8u32));
        assert_eq!(emoji(content), ["👍", "🎉"]);
    }
}
