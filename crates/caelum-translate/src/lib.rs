// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Translates messages on the device: their text goes nowhere.
//!
//! The engine and the models are those of Firefox's page translation, all
//! under free licenses, and the same on every platform. A model translates
//! into or from English, so between two other languages it takes two. Each is
//! downloaded the first time it is needed, 15 to 40 MB, and kept. The app has
//! the list of them built in with their hashes (see
//! `scripts/translation-models.py`), and uses no file that is another.

mod models;
mod names;

use std::path::Path;
use std::sync::LazyLock;

use anyhow::{Context as _, Result, anyhow};
use fasttext::FastText;
use fxtranslate::engine::Engine;

/// What English goes by, which every model translates into or from.
const HUB: &str = "en";
/// The longest text to look at to tell its language, in characters.
const TOLD_BY: usize = 2000;
/// How many languages to consider for a text. Those that cannot be translated
/// are often a wrong guess at a few words.
const GUESSES: usize = 5;

/// A message in another language than it was written in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Translation {
    pub text: String,
    /// The language it was written in, by its tag.
    pub source: String,
}

/// Why there is no translation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    /// It is not clear which language the text is in.
    UnknownLanguage,
    /// The text is in the language asked for.
    SameLanguage,
    /// There is no model that translates into the language asked for.
    NoModel,
    /// The model could not be downloaded.
    Download,
    /// Something else, which the log says more of.
    Failed,
}

/// Translates `text` into the language `target` names by its tag. Models are
/// kept in `folder`; `downloading` is told the megabytes to download before
/// that starts, if any are missing.
pub async fn translate(
    text: String,
    target: &str,
    folder: &Path,
    downloading: impl Fn(u64),
) -> Result<Translation, Problem> {
    let source = language_of(&text).ok_or(Problem::UnknownLanguage)?;
    if source == target {
        return Err(Problem::SameLanguage);
    }
    let route = route(&source, target).ok_or(Problem::NoModel)?;
    let mut missing = Vec::new();
    for pair in &route {
        missing.extend(models::missing(pair, folder));
    }
    if !missing.is_empty() {
        let bytes: u64 = missing.iter().map(|file| file.download).sum();
        downloading(bytes.div_ceil(1_000_000));
        models::download(&missing, folder).await.map_err(|e| {
            log::warn!("downloading a translation model: {e:#}");
            Problem::Download
        })?;
    }
    let folder = folder.to_owned();
    let translated = tokio::task::spawn_blocking(move || {
        route.iter().try_fold(text, |text, pair| {
            let engine = models::load(pair, &folder)?;
            Ok::<_, anyhow::Error>(by_line(&text, |line| engine.translate_long(line)))
        })
    });
    match translated.await {
        Ok(Ok(text)) => Ok(Translation { text, source }),
        Ok(Err(e)) => {
            log::warn!("translating: {e:#}");
            Err(Problem::Failed)
        }
        Err(e) => {
            log::warn!("translating: {e}");
            Err(Problem::Failed)
        }
    }
}

/// What a language is called in English, and in the language itself.
pub fn language_name(tag: &str) -> Option<(&'static str, &'static str)> {
    let known = names::NAMES.iter().find(|(known, ..)| *known == tag)?;
    Some((known.1, known.2))
}

/// Whether anything can be translated into the language.
pub fn translates_into(target: &str) -> bool {
    target == HUB || models::exists(&format!("{HUB}-{target}"))
}

/// The models that lead from one language to the other, in turn.
fn route(source: &str, target: &str) -> Option<Vec<String>> {
    let mut route = Vec::new();
    if source != HUB {
        route.push(into_hub(source)?);
    }
    if target != HUB {
        route.push(format!("{HUB}-{target}"));
    }
    route
        .iter()
        .all(|pair| models::exists(pair))
        .then_some(route)
}

/// The model that translates a language into English.
fn into_hub(source: &str) -> Option<String> {
    let model = match source {
        // Too close to each other to be told apart by a few words: one model
        // reads all three.
        "bs" | "hr" | "sr" => "hbs",
        other => other,
    };
    let pair = format!("{model}-{HUB}");
    models::exists(&pair).then_some(pair)
}

/// The language a text is in, by its tag, of those that can be translated.
fn language_of(text: &str) -> Option<String> {
    // fastText's language identification: https://fasttext.cc
    static IDENTIFIER: LazyLock<Option<FastText>> = LazyLock::new(|| {
        let model = FastText::load(&mut &include_bytes!("../lid.176.ftz")[..]);
        model
            .inspect_err(|e| log::error!("reading the model that tells languages: {e}"))
            .ok()
    });
    // Links and names of people are in no language.
    let words = text
        .split_whitespace()
        .filter(|word| !word.contains("://") && !word.starts_with(['@', '#', ':']));
    let words: Vec<&str> = words
        .filter(|word| word.chars().any(char::is_alphabetic))
        .collect();
    if words.is_empty() {
        return None;
    }
    let words: String = words.join(" ").chars().take(TOLD_BY).collect();
    let told = IDENTIFIER
        .as_ref()?
        .predict(&words.to_lowercase(), GUESSES, 0.);
    // The likeliest first.
    let tags = told
        .iter()
        .filter_map(|guess| guess.label.strip_prefix("__label__"));
    tags.map(|tag| match tag {
        "no" => "nb",
        "sh" => "sr",
        other => other,
    })
    .find(|tag| *tag == HUB || into_hub(tag).is_some())
    .map(str::to_owned)
}

/// Translates each line that has words in it, and keeps the others, as models
/// know nothing of lines.
fn by_line(text: &str, translate: impl Fn(&str) -> String) -> String {
    let lines = text.split('\n').map(|line| {
        let words = line.trim();
        if !words.chars().any(char::is_alphabetic) {
            return line.to_owned();
        }
        let start = &line[..line.len() - line.trim_start().len()];
        format!("{start}{}", translate(words).trim())
    });
    lines.collect::<Vec<_>>().join("\n")
}

/// The engine for a model, from its files.
fn engine(model: &[u8], source: &[u8], target: &[u8], shortlist: &[u8]) -> Result<Engine> {
    let engine = Engine::from_bytes(model, source, target)
        .map_err(|e| anyhow!("{e}"))
        .context("reading the model")?;
    Ok(engine.with_shortlist_bytes(shortlist))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_messages_are_told_apart() {
        for (language, text) in [
            ("en", "How are you?"),
            ("en", "See you tomorrow"),
            ("de", "Bis morgen!"),
            ("de", "Hallo, wie geht es dir?"),
            ("fr", "On se voit demain"),
            ("es", "Hola, ¿cómo estás?"),
            ("nl", "Hoe gaat het met je?"),
            ("sk", "Dobrý deň, môžete mi prosím poslať ten dokument?"),
            ("ru", "Как дела сегодня?"),
            ("ja", "明日会いましょう"),
            ("ko", "내일 만나요"),
            ("zh", "明天见，你好吗"),
            ("hi", "आप कैसे हैं?"),
        ] {
            assert_eq!(language_of(text).as_deref(), Some(language), "{text}");
        }
        assert_eq!(language_of("https://example.org/bonjour 👍 12:30"), None);
        let linked = "https://example.org/the/weather/today Bis morgen dann!";
        assert_eq!(language_of(linked).as_deref(), Some("de"));
    }

    #[test]
    fn other_languages_go_through_english() {
        let route = |source, target| route(source, target).map(|r| r.join(" "));
        assert_eq!(route("de", "en").as_deref(), Some("de-en"));
        assert_eq!(route("en", "fr").as_deref(), Some("en-fr"));
        assert_eq!(route("ja", "de").as_deref(), Some("ja-en en-de"));
        assert_eq!(route("sr", "de").as_deref(), Some("hbs-en en-de"));
        assert_eq!(route("de", "mk"), None);
        assert!(translates_into("en") && translates_into("sk"));
        assert!(!translates_into("mk"));
    }

    #[test]
    fn what_is_translated_has_a_name() {
        for pair in models::pairs() {
            let (source, target) = pair.split_once('-').unwrap();
            for tag in [source, target].into_iter().filter(|tag| *tag != "hbs") {
                assert!(language_name(tag).is_some(), "{tag}");
            }
        }
    }

    #[test]
    fn lines_stay_lines() {
        let text = "Eins\n\n  zwei drei\n---";
        assert_eq!(
            by_line(text, |line| format!("<{line}> ")),
            "<Eins>\n\n  <zwei drei>\n---"
        );
    }

    /// Downloads two models: `cargo test -p caelum-translate -- --ignored`.
    #[tokio::test]
    #[ignore = "needs the network"]
    async fn a_message_is_translated() {
        let dir = tempfile::tempdir().unwrap();
        let told = std::cell::Cell::new(0);
        let text = "Hallo, wie geht es dir?\n\nBis morgen!".to_owned();
        let into = async |text: String, target| {
            told.set(0);
            translate(text, target, dir.path(), |megabytes| told.set(megabytes)).await
        };
        let english = into(text.clone(), "en").await.unwrap();
        assert_eq!(english.source, "de");
        assert_eq!(english.text, "Hello, how are you?\n\nSee you tomorrow!");
        assert!((15..45).contains(&told.get()), "{}", told.get());
        let french = into(text, "fr").await.unwrap();
        assert!(french.text.contains("demain"), "{french:?}");
        assert!((15..45).contains(&told.get()), "{}", told.get());
        // Kept from before.
        into("Guten Morgen, liebe Leute".into(), "en")
            .await
            .unwrap();
        assert_eq!(told.get(), 0);
        let same = into("Good morning, everyone".into(), "en").await;
        assert_eq!(same, Err(Problem::SameLanguage));
    }
}
