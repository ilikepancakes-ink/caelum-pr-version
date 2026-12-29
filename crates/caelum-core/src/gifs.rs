// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! GIF search through KLIPY, with the user's own API key: Caelum
//! ships no key of its own, so each user signs up for a KLIPY
//! account and adds their key in the settings. Searches go to
//! `GET {base}/gifs/search?q=…`, `GET {base}/gifs/trending` and
//! `GET {base}/gifs/categories`, where the base carries the key.
//!
//! A GIF the user picks is downloaded and sent as an attachment, as
//! any picture is, so it shows in encrypted chats and in clients that
//! do not embed links.

use anyhow::{Context as _, Result, bail};
use serde::Deserialize;

/// Where a user makes their own KLIPY account and key.
pub const SIGN_UP: &str = "https://partner.klipy.com";

/// The KLIPY API's address for the user's own key.
pub fn base(key: &str) -> String {
    format!("https://api.klipy.com/api/v1/{}", escaped(key.trim()))
}

/// The largest GIF to download to show or send.
const MAX_BYTES: usize = 16 << 20;
/// The longest answer to read from the proxy.
const MAX_ANSWER: usize = 4 << 20;

/// One GIF the proxy offered, or one the user saved.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, Deserialize)]
pub struct Gif {
    /// What KLIPY calls it, or empty for one from a pasted link.
    #[serde(default)]
    pub slug: String,
    /// What it shows, in words.
    pub title: String,
    /// A small copy, to show in the picker.
    pub preview_url: String,
    /// The GIF itself, to download and send.
    pub url: String,
    pub width: u32,
    pub height: u32,
}

/// A kind of GIF to browse, as the proxy lists them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GifCategory {
    pub name: String,
    pub query: String,
    pub preview_url: String,
}

/// A page of GIFs, and whether another follows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GifPage {
    pub gifs: Vec<Gif>,
    pub has_next: bool,
}

#[derive(Deserialize)]
struct Answer<T> {
    result: bool,
    data: T,
}

#[derive(Deserialize)]
struct Page {
    data: Vec<Item>,
    #[serde(default)]
    has_next: bool,
}

#[derive(Deserialize)]
struct Item {
    #[serde(default)]
    slug: String,
    #[serde(default)]
    title: String,
    file: Files,
}

/// The copies KLIPY has of a GIF, largest first.
#[derive(Deserialize)]
struct Files {
    hd: Option<Formats>,
    md: Option<Formats>,
    sm: Option<Formats>,
    xs: Option<Formats>,
}

#[derive(Deserialize)]
struct Formats {
    gif: Option<Rendition>,
}

#[derive(Clone, Deserialize)]
struct Rendition {
    url: String,
    #[serde(default)]
    width: u32,
    #[serde(default)]
    height: u32,
}

impl Item {
    fn gif(self) -> Option<Gif> {
        let sizes = [self.file.hd, self.file.md, self.file.sm, self.file.xs];
        let mut renditions = sizes
            .into_iter()
            .flatten()
            .filter_map(|formats| formats.gif)
            .filter(|gif| gif.url.starts_with("https://"));
        let full = renditions.next()?;
        // The smallest copy there is, for the grid; the largest, to send.
        let preview = renditions.next_back().unwrap_or_else(|| full.clone());
        Some(Gif {
            slug: self.slug,
            title: self.title,
            preview_url: preview.url,
            url: full.url,
            width: full.width,
            height: full.height,
        })
    }
}

/// The GIFs in a search or trending answer from KLIPY.
pub fn parse_page(bytes: &[u8]) -> Result<GifPage> {
    let answer: Answer<Page> =
        serde_json::from_slice(bytes).context("KLIPY answered something unreadable")?;
    if !answer.result {
        bail!("KLIPY could not answer");
    }
    Ok(GifPage {
        gifs: answer.data.data.into_iter().filter_map(Item::gif).collect(),
        has_next: answer.data.has_next,
    })
}

#[derive(Deserialize)]
struct Categories {
    categories: Vec<Category>,
}

#[derive(Deserialize)]
struct Category {
    category: String,
    query: String,
    preview_url: String,
}

/// The categories in an answer from KLIPY.
pub fn parse_categories(bytes: &[u8]) -> Result<Vec<GifCategory>> {
    let answer: Answer<Categories> =
        serde_json::from_slice(bytes).context("KLIPY answered something unreadable")?;
    if !answer.result {
        bail!("KLIPY could not answer");
    }
    Ok(answer
        .data
        .categories
        .into_iter()
        .filter(|c| c.preview_url.starts_with("https://"))
        .map(|c| GifCategory {
            name: c.category,
            query: c.query,
            preview_url: c.preview_url,
        })
        .collect())
}

/// `text` as a query value.
fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

async fn get(url: &str, most: usize) -> Result<Vec<u8>> {
    let client = reqwest::Client::builder()
        .user_agent(concat!("Caelum/", env!("CARGO_PKG_VERSION")))
        .build()
        .context("starting the GIF client")?;
    let answer = client.get(url).send().await.context("asking KLIPY")?;
    if !answer.status().is_success() {
        bail!("KLIPY answered {}", answer.status());
    }
    let bytes = answer.bytes().await.context("reading the GIF answer")?;
    if bytes.len() > most {
        bail!("the GIF answer is too large");
    }
    Ok(bytes.to_vec())
}

/// GIFs matching `query`, a page of them, through KLIPY, at the `base` their key makes.
pub async fn search(base: &str, query: &str, page: u32) -> Result<GifPage> {
    let url = format!(
        "{}/gifs/search?q={}&page={page}&per_page=24",
        base.trim_end_matches('/'),
        escaped(query)
    );
    parse_page(&get(&url, MAX_ANSWER).await?)
}

/// The GIFs trending now, a page of them, through KLIPY, at the `base` their key makes.
pub async fn trending(base: &str, page: u32) -> Result<GifPage> {
    let url = format!(
        "{}/gifs/trending?page={page}&per_page=24",
        base.trim_end_matches('/')
    );
    parse_page(&get(&url, MAX_ANSWER).await?)
}

/// The categories to browse, through KLIPY, at the `base` their key makes.
pub async fn categories(base: &str) -> Result<Vec<GifCategory>> {
    let url = format!("{}/gifs/categories", base.trim_end_matches('/'));
    parse_categories(&get(&url, MAX_ANSWER).await?)
}

/// The GIF at `url`, downloaded to show or to send. Only `https`, and
/// only so large: a pasted link is whatever the user was given.
pub async fn download(url: &str) -> Result<Vec<u8>> {
    if !url.starts_with("https://") {
        bail!("a GIF link must start with https://");
    }
    let bytes = get(url, MAX_BYTES).await?;
    if !bytes.starts_with(b"GIF8") {
        bail!("that link is not a GIF");
    }
    Ok(bytes)
}

/// Whether `text` is a link to a GIF file, as pasted into the composer
/// or the GIF tab's search.
pub fn gif_link(text: &str) -> Option<&str> {
    let text = text.trim();
    if !text.starts_with("https://") || text.contains(char::is_whitespace) {
        return None;
    }
    let path = text.split(['?', '#']).next().unwrap_or(text);
    path.to_lowercase().ends_with(".gif").then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &[u8] = br#"{
        "result": true,
        "data": {
            "data": [{
                "id": 8041071659142944,
                "slug": "hello-hi-662",
                "title": "Hello",
                "file": {
                    "hd": {"gif": {"url": "https://static.klipy.com/hd.gif", "width": 480, "height": 270, "size": 9000}},
                    "sm": {"gif": {"url": "https://static.klipy.com/sm.gif", "width": 220, "height": 124, "size": 2000}}
                }
            }, {
                "slug": "no-file",
                "title": "Nothing",
                "file": {}
            }],
            "current_page": 1,
            "per_page": 24,
            "has_next": true
        }
    }"#;

    #[test]
    fn a_page_of_gifs_is_read() {
        let page = parse_page(PAGE).unwrap();
        assert!(page.has_next);
        assert_eq!(
            page.gifs,
            [Gif {
                slug: "hello-hi-662".into(),
                title: "Hello".into(),
                preview_url: "https://static.klipy.com/sm.gif".into(),
                url: "https://static.klipy.com/hd.gif".into(),
                width: 480,
                height: 270,
            }]
        );
        assert!(parse_page(br#"{"result": false, "data": {}}"#).is_err());
        assert!(parse_page(b"not json").is_err());
    }

    #[test]
    fn categories_are_read() {
        let found = parse_categories(
            br#"{"result": true, "data": {"locale": "en_US", "categories": [
                {"category": "high five", "query": "high five",
                 "preview_url": "https://static.klipy.com/x.gif"}
            ]}}"#,
        )
        .unwrap();
        assert_eq!(found[0].name, "high five");
        assert_eq!(found[0].query, "high five");
    }

    #[test]
    fn queries_are_escaped_and_links_recognised() {
        assert_eq!(escaped("happy birthday!"), "happy%20birthday%21");
        assert_eq!(
            gif_link(" https://example.org/cat.gif?x=1 "),
            Some("https://example.org/cat.gif?x=1")
        );
        assert_eq!(gif_link("https://example.org/cat.png"), None);
        assert_eq!(gif_link("http://example.org/cat.gif"), None);
        assert_eq!(gif_link("look https://example.org/cat.gif"), None);
    }
}
