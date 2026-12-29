// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The models: which there are, downloading and keeping their files.

use std::collections::BTreeMap;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use anyhow::{Context as _, Result, bail};
use fxtranslate::engine::Engine;
use serde::Deserialize;
use sha2::{Digest as _, Sha256};

/// The most a file may unpack to.
const MAX_FILE: u64 = 200_000_000;

#[derive(Deserialize)]
struct List {
    /// Where the files are.
    base: String,
    /// By the languages they translate from and into, as `de-en`.
    models: BTreeMap<String, Model>,
}

#[derive(Deserialize)]
struct Model {
    model: File,
    /// Which words of one language the ones of the other can become.
    shortlist: File,
    /// The words of both languages, or else those of each.
    vocab: Option<File>,
    source_vocab: Option<File>,
    target_vocab: Option<File>,
}

#[derive(Deserialize)]
pub(crate) struct File {
    path: String,
    /// The size of the download, in bytes.
    pub download: u64,
    /// The hash of what it unpacks to.
    sha256: String,
}

static LIST: LazyLock<List> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../models.json")).expect("the list of models is valid")
});

impl Model {
    fn source_vocab(&self) -> Option<&File> {
        self.vocab.as_ref().or(self.source_vocab.as_ref())
    }

    fn target_vocab(&self) -> Option<&File> {
        self.vocab.as_ref().or(self.target_vocab.as_ref())
    }

    fn files(&self) -> impl Iterator<Item = &File> {
        let vocabs = [&self.vocab, &self.source_vocab, &self.target_vocab];
        [&self.model, &self.shortlist]
            .into_iter()
            .chain(vocabs.into_iter().flatten())
    }
}

impl File {
    /// Where it is kept, by its content.
    fn place(&self, folder: &Path) -> PathBuf {
        folder.join(&self.sha256)
    }

    fn is(&self, content: &[u8]) -> bool {
        let hash = Sha256::digest(content);
        let hash: String = hash.iter().map(|byte| format!("{byte:02x}")).collect();
        hash == self.sha256
    }

    fn read(&self, folder: &Path) -> Result<Vec<u8>> {
        let place = self.place(folder);
        let content = std::fs::read(&place)?;
        if !self.is(&content) {
            // The next try downloads it again.
            let _ = std::fs::remove_file(&place);
            bail!("{} is damaged", place.display());
        }
        Ok(content)
    }
}

pub(crate) fn exists(pair: &str) -> bool {
    LIST.models.contains_key(pair)
}

#[cfg(test)]
pub(crate) fn pairs() -> impl Iterator<Item = &'static str> {
    LIST.models.keys().map(String::as_str)
}

/// The files of a model that are not in `folder` yet.
pub(crate) fn missing(pair: &str, folder: &Path) -> Vec<&'static File> {
    let model = LIST.models.get(pair);
    let files = model.into_iter().flat_map(Model::files);
    files.filter(|file| !file.place(folder).is_file()).collect()
}

/// Downloads files into `folder`, each only once it is whole and what the
/// list says it is.
pub(crate) async fn download(files: &[&File], folder: &Path) -> Result<()> {
    // Two messages may need the same model.
    static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _one = ONE_AT_A_TIME.lock().await;
    std::fs::create_dir_all(folder).with_context(|| format!("creating {}", folder.display()))?;
    let client = client()?;
    for file in files {
        let place = file.place(folder);
        if place.is_file() {
            continue;
        }
        let url = format!("{}/{}", LIST.base, file.path);
        let mut answer = client.get(&url).send().await?.error_for_status()?;
        let mut packed = Vec::new();
        while let Some(chunk) = answer.chunk().await? {
            packed.extend_from_slice(&chunk);
            if packed.len() as u64 > file.download {
                bail!("{url} is larger than it should be");
            }
        }
        let mut content = Vec::new();
        flate2::read::GzDecoder::new(&packed[..])
            .take(MAX_FILE)
            .read_to_end(&mut content)
            .with_context(|| format!("unpacking {url}"))?;
        if !file.is(&content) {
            bail!("{url} is not the file it should be");
        }
        let partial = place.with_extension("partial");
        std::fs::write(&partial, content)?;
        std::fs::rename(&partial, &place)?;
    }
    Ok(())
}

fn client() -> Result<reqwest::Client> {
    // Without a name, or a referrer: it is a file like any other.
    let builder = reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(20))
        .read_timeout(std::time::Duration::from_secs(30));
    // The authorities the platform gives (Android), or else its verifier.
    let builder = match caelum_core::tls::http_config() {
        Some(config) => builder.tls_backend_preconfigured(config),
        None => builder,
    };
    Ok(builder.build()?)
}

/// The engine of a model whose files are all in `folder`.
pub(crate) fn load(pair: &str, folder: &Path) -> Result<Engine> {
    let model = LIST.models.get(pair).context("there is no such model")?;
    let source = model.source_vocab().context("it has no vocabulary")?;
    let target = model.target_vocab().context("it has no vocabulary")?;
    crate::engine(
        &model.model.read(folder)?,
        &source.read(folder)?,
        &target.read(folder)?,
        &model.shortlist.read(folder)?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_model_is_complete() {
        assert!(LIST.base.starts_with("https://"));
        for (pair, model) in &LIST.models {
            assert!(pair.starts_with("en-") || pair.ends_with("-en"), "{pair}");
            assert!(model.source_vocab().is_some(), "{pair}");
            assert!(model.target_vocab().is_some(), "{pair}");
            assert!(model.files().all(|file| file.sha256.len() == 64), "{pair}");
        }
    }

    #[test]
    fn a_damaged_file_is_downloaded_again() {
        let dir = tempfile::tempdir().unwrap();
        let count = missing("de-en", dir.path()).len();
        let model = &LIST.models["de-en"].model;
        std::fs::write(model.place(dir.path()), b"half of it").unwrap();
        assert_eq!(missing("de-en", dir.path()).len(), count - 1);
        assert!(load("de-en", dir.path()).is_err());
        assert_eq!(missing("de-en", dir.path()).len(), count);
    }
}
