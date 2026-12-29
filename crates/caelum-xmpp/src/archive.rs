// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Loading a conversation's older messages, a page at a time, from the
//! archive of the server or the room (XEP-0313).

use std::collections::HashMap;

use anyhow::Result;
use tokio_xmpp::jid::{BareJid, Jid};
use tokio_xmpp::minidom::Element;
use tokio_xmpp::parsers::data_forms::{DataForm, DataFormType, Field};
use tokio_xmpp::parsers::iq::Iq;
use tokio_xmpp::parsers::rsm::SetQuery;
use tokio_xmpp::parsers::{mam, ns};

use crate::Session;

/// The messages asked for from the archive.
#[derive(Default)]
pub(crate) struct ArchiveSession {
    /// How far back each conversation was loaded.
    pub history: HashMap<BareJid, Pages>,
    /// Queries in flight, by query id.
    pub queries: HashMap<String, MamQuery>,
    /// Query id by IQ id, to match the final `<fin/>` result.
    pub iqs: HashMap<String, String>,
}

/// Messages requested per MAM page.
pub(crate) const MAM_PAGE: usize = 30;

/// Paging state of one conversation's archive.
#[derive(Default)]
pub(crate) struct Pages {
    /// Archive id of the oldest message fetched so far.
    pub oldest: Option<String>,
    pub complete: bool,
    pub in_flight: bool,
    /// When the oldest message fetched so far was sent.
    pub reached: Option<i64>,
    /// Pages asked for.
    pub pages: u32,
}

pub(crate) struct MamQuery {
    pub conversation: BareJid,
    /// The archive the results must come from.
    pub archive: BareJid,
}

impl Session {
    /// Requests the page of archived messages before the oldest one seen.
    pub(crate) async fn query_archive(&mut self, conversation: BareJid) -> Result<()> {
        let group = self.rooms.contains_key(&conversation);
        let history = self
            .archive
            .history
            .entry(conversation.clone())
            .or_default();
        history.in_flight = true;
        history.pages += 1;
        let before = history.oldest.clone().unwrap_or_default();

        let query_id = self.next_id("q");
        let iq_id = self.next_id("mam");
        let fields = if group {
            vec![]
        } else {
            vec![Field::text_single(
                "with",
                &self.address(&conversation).to_string(),
            )]
        };
        let query = mam::Query {
            queryid: Some(mam::QueryId(query_id.clone())),
            node: None,
            form: Some(DataForm::new(DataFormType::Submit, ns::MAM, fields)),
            set: Some(SetQuery {
                max: Some(MAM_PAGE),
                after: None,
                before: Some(before),
                index: None,
            }),
            flip_page: false,
        };
        let archive = if group {
            conversation.clone()
        } else {
            self.own.clone()
        };
        let mut iq = Iq::from_set(iq_id.clone(), query);
        if group {
            iq = iq.with_to(Jid::from(conversation.clone()));
        }
        self.archive.queries.insert(
            query_id.clone(),
            MamQuery {
                conversation,
                archive,
            },
        );
        self.archive.iqs.insert(iq_id, query_id);
        self.send(iq.into()).await
    }

    pub(crate) async fn on_mam_fin(
        &mut self,
        query_id: &str,
        payload: Option<Element>,
        from: Option<Jid>,
    ) -> Result<()> {
        let Some(query) = self.archive.queries.remove(query_id) else {
            return Ok(());
        };
        self.save_omemo_history();
        let from_archive = from
            .map(|f| f.to_bare())
            .unwrap_or_else(|| self.own.clone());
        if from_archive != query.archive {
            return Ok(());
        }
        let fin = payload.and_then(|p| mam::Fin::try_from(p).ok());
        let history = self
            .archive
            .history
            .entry(query.conversation.clone())
            .or_default();
        history.in_flight = false;
        match fin {
            Some(fin) => {
                if let Some(first) = fin.set.first {
                    history.oldest = Some(first.item);
                }
                if fin.complete || fin.set.count == Some(0) || history.oldest.is_none() {
                    history.complete = true;
                }
            }
            None => history.complete = true,
        }
        self.archive_answered(&query.conversation).await
    }
}
