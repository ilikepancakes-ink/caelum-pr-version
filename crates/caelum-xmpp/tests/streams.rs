// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! What the patched tokio-xmpp carries over an XML stream.

use futures_util::{SinkExt as _, StreamExt as _};
use tokio::io::BufStream;
use tokio_xmpp::minidom::Element;
use tokio_xmpp::parsers::ns;
use tokio_xmpp::parsers::stream_features::StreamFeatures;
use tokio_xmpp::xmlstream::{StreamHeader, Timeouts, accept_stream, initiate_stream};

/// Sends `elements` over one stream, and returns them as they arrive.
async fn carried(elements: Vec<Element>) -> Vec<Element> {
    let (client, server) = tokio::io::duplex(65536);
    let count = elements.len();
    let sending = tokio::spawn(async move {
        let stream = accept_stream(
            BufStream::new(server),
            ns::JABBER_CLIENT,
            Timeouts::default(),
        )
        .await
        .unwrap();
        let stream = stream.send_header(StreamHeader::default()).await.unwrap();
        let mut stream = stream
            .send_features::<Element>(&StreamFeatures::default())
            .await
            .unwrap();
        for element in &elements {
            stream.send(element).await.unwrap();
        }
        // Until the other side has them all.
        let _ = stream.next().await;
    });
    let stream = initiate_stream(
        BufStream::new(client),
        ns::JABBER_CLIENT,
        StreamHeader::default(),
        Timeouts::default(),
    )
    .await
    .unwrap();
    let (_, mut stream) = stream.recv_features::<Element>().await.unwrap();
    let mut arrived = Vec::new();
    while arrived.len() < count {
        arrived.push(stream.next().await.unwrap().unwrap());
    }
    drop(stream);
    sending.await.unwrap();
    arrived
}

fn element(attribute: &str, text: &str) -> Element {
    let mut element: Element = "<data xmlns='urn:example' id=''/>".parse().unwrap();
    *element.attrs_mut().iter_mut().next().unwrap().1 = attribute.to_owned();
    element.append_text(text);
    element
}

#[tokio::test]
async fn characters_xml_forbids_are_left_out() {
    let sent = vec![
        element("a\u{1b}b", "\0red\u{ffff}\t\n\r\u{7f}é🐱"),
        element("", "after"),
    ];
    let arrived = carried(sent).await;
    assert_eq!(arrived[0].attr("id"), Some("ab"));
    assert_eq!(arrived[0].text(), "red\t\n\r\u{7f}é🐱");
    assert_eq!(arrived[1].text(), "after");
}

#[tokio::test]
async fn long_attributes_arrive() {
    let sent = vec![element(&"A".repeat(500_000), "a picture"), element("", "b")];
    assert_eq!(carried(sent.clone()).await, sent);
}
