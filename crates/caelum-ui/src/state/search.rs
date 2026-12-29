// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The search of the open conversation.

use caelum_core::{ConversationCommand, Message};
use gpui::Context;

use super::ChatState;

/// A search of the open conversation.
#[derive(Default)]
pub struct Search {
    /// What was searched for; empty before the first search.
    pub query: String,
    pub loading: bool,
    pub messages: Vec<Message>,
    pub note: Option<String>,
    pub error: Option<String>,
    /// It is going on through older history than the device holds.
    pub further: bool,
    /// How far back it went on.
    pub back_to_ms: Option<i64>,
    /// It went through the whole history.
    pub whole: bool,
}

impl ChatState {
    /// Shows the search of the open conversation.
    pub fn open_search(&mut self, cx: &mut Context<Self>) {
        if self.active_conversation.is_some() && self.search.is_none() {
            self.search = Some(Search::default());
            cx.notify();
        }
    }

    pub fn close_search(&mut self, cx: &mut Context<Self>) {
        self.stop_searching(cx);
        self.search = None;
        cx.notify();
    }

    /// Searches the open conversation for `query`.
    pub fn search(&mut self, query: String, cx: &mut Context<Self>) {
        self.stop_searching(cx);
        let query = query.trim().to_owned();
        self.search = Some(Search {
            loading: !query.is_empty(),
            query: query.clone(),
            ..Search::default()
        });
        if !query.is_empty() {
            self.send_to_open(|conversation| ConversationCommand::Search {
                conversation,
                query,
            });
        }
        cx.notify();
    }

    /// Goes on with the search through older history than the device holds.
    pub fn search_further(&mut self, cx: &mut Context<Self>) {
        let Some(search) = self
            .search
            .as_mut()
            .filter(|s| !s.further && !s.loading && !s.query.is_empty())
        else {
            return;
        };
        search.further = true;
        search.error = None;
        let query = search.query.clone();
        let known = search.messages.iter().map(|m| m.id.clone()).collect();
        self.send_to_open(|conversation| ConversationCommand::SearchFurther {
            conversation,
            query,
            known,
        });
        cx.notify();
    }

    /// Stops [`Self::search_further`], keeping what it found.
    pub fn stop_searching(&mut self, cx: &mut Context<Self>) {
        if let Some(search) = self.search.as_mut().filter(|s| s.further) {
            search.further = false;
            self.send_to_open(ConversationCommand::StopSearch);
            cx.notify();
        }
    }
}
