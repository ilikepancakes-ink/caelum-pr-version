// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Link previews: from the homeserver, which fetches the page itself, or
//! from the message, whose sender did that (MSC4095). The latter may show
//! anything, so only encrypted messages are believed, as otherwise the
//! homeserver would learn their links. In others, what the message brings
//! only says which link shows a preview.
//!
//! These are read from the event's JSON: with ruma's fields for them, one
//! odd value would make the whole message unreadable.
use std::io::Cursor;
use std::sync::Arc;

use anyhow::{Context as _, Result};
use caelum_core::links::{all_links, first_link};
use caelum_core::{LinkPreview, LinkPreviewResult, PreviewedLink};
use caelum_image::Thumbnail;
use matrix_sdk::Client;
use matrix_sdk::media::{MediaFormat, MediaRequestParameters};
use matrix_sdk::ruma::OwnedMxcUri;
use matrix_sdk::ruma::events::AnySyncTimelineEvent;
use matrix_sdk::ruma::events::room::{EncryptedFile, MediaSource};
use matrix_sdk::ruma::media::Method;
use matrix_sdk::ruma::serde::Raw;
use matrix_sdk_ui::timeline::EventTimelineItem;
use serde_json::{Map, Value, json};

use crate::error::SdkResult as _;

/// Side of the picture a preview asks for.
const IMAGE_SIZE: u32 = 400;

/// The names of the list in a message's content, and of what is in it
/// besides what a homeserver says of a page: final ones first, then those in
/// use until the proposal is accepted.
const LIST: [&str; 2] = ["m.url_previews", "com.beeper.linkpreviews"];
const LINK: [&str; 2] = ["matrix:matched_url", "matched_url"];
const PICTURE: [&str; 2] = ["matrix:image:encrypted", "beeper:image:encryption"];

type Fields = Map<String, Value>;

fn field<'a>(fields: &'a Fields, names: [&str; 2]) -> Option<&'a Value> {
    names.iter().find_map(|name| fields.get(*name))
}

fn text(fields: &Fields, name: &str) -> Option<String> {
    let words = fields.get(name)?.as_str()?.split_whitespace();
    Some(words.collect::<Vec<_>>().join(" ")).filter(|text| !text.is_empty())
}

/// What the homeserver says `url` shows.
pub async fn fetch(client: &Client, url: &str) -> LinkPreviewResult {
    match page(client, url).await {
        Ok(Some(page)) => show(client, url, &page).await,
        Ok(None) => LinkPreviewResult::Nothing,
        Err(e) => LinkPreviewResult::Failed(crate::error::plain(&e)),
    }
}

/// The homeserver's details of a page.
async fn page(client: &Client, url: &str) -> matrix_sdk::Result<Option<Fields>> {
    let data = client.media().get_media_preview(url, None).await?;
    Ok(data.and_then(|data| serde_json::from_str(data.get()).ok()))
}

/// What the details of a page show, whoever they are from.
pub async fn show(client: &Client, url: &str, page: &Fields) -> LinkPreviewResult {
    let mut preview = LinkPreview {
        url: url.to_owned(),
        title: text(page, "og:title"),
        description: text(page, "og:description"),
        site: text(page, "og:site_name"),
        image: None,
    };
    if preview.title.is_none() && preview.description.is_none() {
        return LinkPreviewResult::Nothing;
    }
    if let Some(request) = picture(page) {
        match client.media().get_media_content(&request, true).await {
            Ok(bytes) => preview.image = Some(Arc::new(bytes)),
            Err(e) => log::debug!("link preview picture: {e}"),
        }
    }
    LinkPreviewResult::Ready(preview)
}

fn picture(page: &Fields) -> Option<MediaRequestParameters> {
    if let Some(file) = field(page, PICTURE) {
        let file: EncryptedFile = serde_json::from_value(file.clone()).ok()?;
        return Some(MediaRequestParameters {
            source: MediaSource::Encrypted(Box::new(file)),
            format: MediaFormat::File,
        });
    }
    let uri: OwnedMxcUri = text(page, "og:image")?.into();
    uri.is_valid().then(|| MediaRequestParameters {
        source: MediaSource::Plain(uri),
        format: crate::convert::thumbnail_format(Method::Scale, IMAGE_SIZE),
    })
}

/// Which link of a message shows a preview.
pub fn shown(event: &EventTimelineItem, body: &str) -> PreviewedLink {
    if first_link(body).is_none() {
        return PreviewedLink::First;
    }
    // Only the server's copy says it, and it shows once it is sent.
    if event.is_local_echo() {
        return PreviewedLink::None;
    }
    let Some(list) = list_of(event, body) else {
        return PreviewedLink::First;
    };
    chosen(&list, body, event.encryption_info().is_some())
}

fn chosen(list: &[Value], body: &str, trusted: bool) -> PreviewedLink {
    let mut links = list.iter();
    let Some((url, page)) = links.find_map(|entry| Some((link(entry, body)?, entry))) else {
        return PreviewedLink::None;
    };
    let says = |name: &str| page.get(name).is_some_and(Value::is_string);
    PreviewedLink::This {
        url,
        sent: trusted && (says("og:title") || says("og:description")),
    }
}

/// What an encrypted message says `url` shows.
pub fn sent(event: &EventTimelineItem, url: &str) -> Option<Fields> {
    event.encryption_info()?;
    let body = event.content().as_message()?.body();
    let mut list = list_of(event, body)?.into_iter();
    let page = list.find(|entry| link(entry, body).as_deref() == Some(url))?;
    page.as_object().cloned()
}

/// The previews that go with a new text of a message, or a copy of it:
/// those of its links that it still has. `None` if that is up to the
/// readers.
pub fn kept(event: &EventTimelineItem, body: &str) -> Option<Fields> {
    let list = still_in(list_of(event, body)?, body)?;
    Some(content(list))
}

fn still_in(list: Vec<Value>, body: &str) -> Option<Vec<Value>> {
    // Without any, its sender wants none.
    let refused = list.is_empty();
    let kept = list.into_iter().filter(|entry| link(entry, body).is_some());
    let kept: Vec<Value> = kept.collect();
    (refused || !kept.is_empty()).then_some(kept)
}

/// The content of a message that brings these previews.
pub fn content(list: Vec<Value>) -> Fields {
    Map::from_iter([(LIST[1].to_owned(), list.into())])
}

/// The link of `body` that an entry in the list is for.
fn link(entry: &Value, body: &str) -> Option<String> {
    let link = first_link(field(entry.as_object()?, LINK)?.as_str()?)?;
    let mut links = all_links(body).into_iter();
    links.any(|at| body[at] == *link).then(|| link.to_owned())
}

/// The previews a message brings, if it says anything about them. An edit
/// may have lost them, as when its sender's app does not know of them, so
/// those the message brought at first count as long as it has their links.
fn list_of(event: &EventTimelineItem, body: &str) -> Option<Vec<Value>> {
    let content_of = |raw: &Raw<AnySyncTimelineEvent>| raw.get_field::<Fields>("content").ok()?;
    let list = |content: Fields| field(&content, LIST)?.as_array().cloned();
    let first = event.original_json().and_then(content_of).and_then(list);
    let Some(edit) = event.latest_edit_json() else {
        return first;
    };
    let edited = content_of(edit).and_then(|content| match content.get("m.new_content")? {
        Value::Object(content) => list(content.clone()),
        _ => None,
    });
    edited.or_else(|| still_in(first?, body))
}

/// What the homeserver says `url` shows, and the same to go along with a
/// message, with a copy of the picture that only its readers can open.
pub async fn prepare(client: &Client, url: &str) -> (LinkPreviewResult, Option<Value>) {
    let page = match page(client, url).await {
        Ok(Some(page)) => page,
        Ok(None) => return (LinkPreviewResult::Nothing, None),
        Err(e) => return (LinkPreviewResult::Failed(crate::error::plain(&e)), None),
    };
    let result = show(client, url, &page).await;
    let LinkPreviewResult::Ready(shown) = &result else {
        return (result, None);
    };
    let picture = match &shown.image {
        Some(bytes) => match upload(client, bytes.clone()).await {
            Ok(picture) => Some(picture),
            Err(e) => {
                log::warn!("link preview without its picture: {e:#}");
                None
            }
        },
        None => None,
    };
    let entry = entry(shown, text(&page, "og:url"), picture);
    (result, Some(entry))
}

/// Uploads a copy of a picture, encrypted: the homeserver keeps its own only
/// for a while.
async fn upload(client: &Client, bytes: Arc<Vec<u8>>) -> Result<(EncryptedFile, Thumbnail)> {
    #[cfg(not(target_family = "wasm"))]
    let copy =
        caelum_core::rt::spawn_blocking(move || caelum_image::copy(&bytes, IMAGE_SIZE)).await?;
    #[cfg(target_family = "wasm")]
    let copy = caelum_image::copy(&bytes, IMAGE_SIZE)?;
    let mut data = Cursor::new(&copy.data);
    let uploading = client.upload_encrypted_file(&mut data);
    let file = uploading.await.into_anyhow().context("uploading it")?;
    Ok((file, copy))
}

fn entry(
    shown: &LinkPreview,
    address: Option<String>,
    picture: Option<(EncryptedFile, Thumbnail)>,
) -> Value {
    let mut entry = Fields::from_iter([(LINK[1].to_owned(), shown.url.clone().into())]);
    let texts = [
        ("og:url", &address),
        ("og:title", &shown.title),
        ("og:description", &shown.description),
        ("og:site_name", &shown.site),
    ];
    for (name, text) in texts {
        if let Some(text) = text {
            entry.insert(name.to_owned(), text.clone().into());
        }
    }
    if let Some((file, copy)) = picture {
        entry.extend([
            (PICTURE[1].to_owned(), json!(file)),
            ("matrix:image:size".to_owned(), copy.data.len().into()),
            ("og:image:type".to_owned(), copy.mime.into()),
            ("og:image:width".to_owned(), copy.width.into()),
            ("og:image:height".to_owned(), copy.height.into()),
        ]);
    }
    entry.into()
}

#[cfg(test)]
mod tests {
    use std::slice::from_ref;

    use super::*;

    const URL: &str = "https://example.org/a";

    fn this(url: &str, sent: bool) -> PreviewedLink {
        let url = url.to_owned();
        PreviewedLink::This { url, sent }
    }

    #[test]
    fn a_message_says_which_link_shows_a_preview() {
        let body = "https://example.org/b, see https://example.org/a.";
        let brought = json!({ "matched_url": URL, "og:title": "A" });
        assert_eq!(chosen(from_ref(&brought), body, true), this(URL, true));
        // Anyone could have written this one: the homeserver is asked.
        assert_eq!(chosen(from_ref(&brought), body, false), this(URL, false));
        let only_named = json!({ "matrix:matched_url": URL });
        assert_eq!(chosen(&[only_named], body, true), this(URL, false));
        // Those that are not for a link in the text do not count.
        let odd = [
            json!("nonsense"),
            json!({ "og:title": "A" }),
            json!({ "matched_url": 1, "og:title": "A" }),
            json!({ "matched_url": "https://example.org", "og:title": "A" }),
            json!({ "matched_url": "file:///etc/passwd", "og:title": "A" }),
        ];
        assert_eq!(chosen(&odd, body, true), PreviewedLink::None);
        let last = [odd.as_slice(), &[brought]].concat();
        assert_eq!(chosen(&last, body, true), this(URL, true));
        assert_eq!(chosen(&[], body, true), PreviewedLink::None);
    }

    #[test]
    fn a_new_text_keeps_the_previews_of_its_links() {
        let entry = |url: &str| json!({ "matched_url": url });
        let list = vec![entry(URL), entry("https://example.org/b")];
        let kept = still_in(list.clone(), "only https://example.org/a");
        assert_eq!(kept, Some(vec![entry(URL)]));
        assert_eq!(still_in(list, "none"), None);
        assert_eq!(still_in(Vec::new(), URL), Some(Vec::new()));
    }

    #[test]
    fn what_is_sent_along_is_read_again() {
        let shown = LinkPreview {
            url: URL.to_owned(),
            title: Some("A".into()),
            description: None,
            site: Some("Example".into()),
            image: None,
        };
        let file: EncryptedFile = serde_json::from_value(json!({
            "url": "mxc://example.org/a",
            "key": {
                "kty": "oct", "key_ops": ["encrypt", "decrypt"], "alg": "A256CTR",
                "k": "GRAgOUnbbkcd-UWoX5kTiIXJII81qwpSCnxLd5X6pxU", "ext": true,
            },
            "iv": "kZeoJfx4ehoAAAAAAAAAAA",
            "hashes": { "sha256": "WDOJYFegjAHNlaJmOhEPpE/3reYeD1pRvPVcta4Tgbg" },
            "v": "v2",
        }))
        .unwrap();
        let copy = Thumbnail {
            data: vec![0; 7],
            mime: "image/png",
            width: 3,
            height: 2,
        };
        let entry = entry(&shown, None, Some((file, copy)));
        assert_eq!(chosen(from_ref(&entry), URL, true), this(URL, true));
        let Value::Object(page) = entry else {
            panic!("not an object");
        };
        let picture = picture(&page).expect("its picture");
        assert!(matches!(picture.source, MediaSource::Encrypted(_)));
        assert_eq!(page["matrix:image:size"], 7);
        assert_eq!(page["og:image:width"], 3);
        // The link names no picture that anyone could open.
        assert!(!page.contains_key("og:image") && !page.contains_key("og:description"));
    }
}
