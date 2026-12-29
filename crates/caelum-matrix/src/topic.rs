// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The formatting of a room's topic (MSC3765): beside the plain text, the
//! event may hold the same as HTML.

use caelum_core::markup::{Block, BlockKind, Rich};
use matrix_sdk::Room;
use matrix_sdk::deserialized_responses::RawAnySyncOrStrippedState as State;
use matrix_sdk::ruma::events::StateEventType;
use matrix_sdk::ruma::events::room::topic::RoomTopicEventContent;
use serde_json::Value;

use crate::html;

/// A room's topic with its formatting, if it has any.
pub(crate) async fn formatted(room: &Room) -> Option<Rich> {
    let event = room.get_state_event(StateEventType::RoomTopic, "").await;
    let content = match event.ok()?? {
        State::Sync(event) => event.get_field("content"),
        State::Stripped(event) => event.get_field("content"),
    };
    read(&content.ok()??)
}

/// The event's content for a topic written as Markdown.
pub(crate) fn content(topic: &str) -> RoomTopicEventContent {
    match topic {
        "" => RoomTopicEventContent::new(String::new()),
        topic => RoomTopicEventContent::markdown(topic),
    }
}

/// The words of a topic, without the Markdown its plain text may have.
pub(crate) fn words(content: &RoomTopicEventContent) -> String {
    let html = content.topic_block.text.find_html();
    let rich = html.and_then(rich).map(|rich| rich.words());
    rich.unwrap_or_else(|| content.topic.trim().to_owned())
}

fn read(content: &Value) -> Option<Rich> {
    let kind = |text: &&Value| match text.get("mimetype") {
        Some(kind) => kind.as_str().unwrap_or_default().to_owned(),
        None => "text/plain".to_owned(),
    };
    let is_html = |text: &&Value| kind(text) == "text/html";
    let block = content
        .get("m.topic")
        .or_else(|| content.get("org.matrix.msc3765.topic"))?;
    let text = match block.get("m.text") {
        // The sender would rather have what comes first.
        Some(texts) => {
            let mut texts = texts.as_array()?.iter();
            texts
                .find(|text| is_html(text) || kind(text) == "text/plain")
                .filter(is_html)?
        }
        // The proposal's first version had the texts right in the block, in
        // any order. Some clients still write that.
        None => block.as_array()?.iter().find(is_html)?,
    };
    rich(text.get("body")?.as_str()?)
}

/// The topic's HTML as plain paragraphs: a topic has no room for headings or
/// tables, and nothing to unfold.
fn rich(topic: &str) -> Option<Rich> {
    let blocks = html::rich(topic)?.blocks.into_iter();
    let blocks = blocks.map(|block| Block {
        kind: BlockKind::Paragraph,
        depth: 0,
        cell: None,
        ..block
    });
    Some(Rich {
        blocks: blocks.collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use caelum_core::markup::Style;
    use serde_json::json;

    fn text(content: Value) -> Option<String> {
        read(&content).map(|rich| rich.words())
    }

    #[test]
    fn a_topic_shows_as_its_sender_formatted_it() {
        let html = json!({"mimetype": "text/html", "body": "<h1>All</h1> about <b>pizza</b>"});
        let plain = json!({"body": "All about **pizza**"});
        let topic = |block: Value| json!({"topic": "All about **pizza**", "m.topic": block});
        let shown = read(&topic(json!({"m.text": [html, plain]}))).unwrap();
        assert_eq!(shown.words(), "All about pizza");
        assert!(shown.blocks.iter().all(|b| b.kind == BlockKind::Paragraph));
        assert_eq!(shown.blocks[1].spans[0].style, Style::Bold);
        // The plain text comes first: its sender would rather have that.
        assert_eq!(text(topic(json!({"m.text": [plain, html]}))), None);
        assert_eq!(text(topic(json!({"m.text": [plain]}))), None);
        assert_eq!(text(topic(json!("nonsense"))), None);
        assert_eq!(text(json!({"topic": "All about **pizza**"})), None);
        // As written before the proposal was done.
        let early = json!({"topic": "x", "org.matrix.msc3765.topic": [plain, html]});
        assert_eq!(text(early).as_deref(), Some("All about pizza"));
    }

    #[test]
    fn markdown_in_a_topic_goes_as_html_too() {
        let written = content("All about **pizza**");
        assert_eq!(written.topic, "All about **pizza**");
        assert_eq!(words(&written), "All about pizza");
        let sent = serde_json::to_value(&written).unwrap();
        assert_eq!(text(sent).as_deref(), Some("All about pizza"));
        // Nothing to format.
        let plain = serde_json::to_value(content("Pizza, 3 * a day")).unwrap();
        assert_eq!(plain["topic"], "Pizza, 3 * a day");
        assert_eq!(text(plain), None);
        assert_eq!(content("").topic, "");
        assert_eq!(words(&content("")), "");
    }
}
