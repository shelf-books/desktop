// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use crate::{files, folder::MAX_COVER, shelf::plain};
use anyhow::{Context, Result};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use ureq::{Agent, tls::TlsConfig};

const ADDRESS: &str = "https://shlf.bid";
const MAX_ANSWER: u64 = 16 * 1024 * 1024;
const FRESH: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// The cover as AVIF, 320 pixels wide.
pub(crate) fn cover_address(id: &str, language: &str) -> String {
    format!("{ADDRESS}/book/{id}/{language}/320.avif")
}

/// The books of shlf.bid. Answers are kept on disk.
pub struct Catalogue {
    agent: Agent,
    cache: PathBuf,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Found {
    pub id: u32,
    pub language: String,
    pub title: String,
    pub authors: Vec<Author>,
    pub year: Option<i32>,
    #[serde(default)]
    pub cover: bool,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Author {
    pub name: String,
}

#[derive(Deserialize)]
struct Page {
    results: Vec<Found>,
}

#[derive(Deserialize)]
struct IsbnMatch {
    book: Found,
}

impl Found {
    pub fn author(&self) -> String {
        let names: Vec<_> = self.authors.iter().map(|it| it.name.as_str()).collect();
        names.join(", ")
    }
}

impl Catalogue {
    /// `cache` is a folder for answers that can be deleted at any time.
    pub fn new(cache: PathBuf) -> Catalogue {
        // The alternative is a second, much larger C library next to the one iroh needs.
        #[expect(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let tls = TlsConfig::builder()
            .unversioned_rustls_crypto_provider(provider)
            .build();
        let config = Agent::config_builder()
            .tls_config(tls)
            .https_only(true)
            .user_agent(concat!("Shelf-desktop/", env!("CARGO_PKG_VERSION")))
            .timeout_global(Some(Duration::from_secs(20)));
        let agent = config.build().new_agent();
        Catalogue { agent, cache }
    }

    pub fn search(&self, query: &str) -> Result<Vec<Found>> {
        Ok(self.get::<Page>("search", Some(query))?.results)
    }

    pub fn isbn(&self, isbn: &str) -> Result<Found> {
        let isbn = files::isbn13(isbn).context("This is not an ISBN")?;
        Ok(self.get::<IsbnMatch>(&format!("isbn/{isbn}"), None)?.book)
    }

    /// All that is known about a book, as the API describes it.
    pub fn work(&self, id: u32) -> Result<Value> {
        self.get(&format!("works/{id}"), None)
    }

    /// The book with this ISBN, else with this title and author. None without internet.
    pub fn find(&self, isbn: &str, title: &str, author: &str) -> Option<Found> {
        if let Ok(found) = self.isbn(isbn) {
            return Some(found);
        }
        let wanted = files::name_key(title, author);
        let found = self.search(&format!("{title} {author}")).ok()?;
        found.into_iter().find(|it| {
            let first = it.authors.first().map_or("", |author| &author.name);
            let names =
                [first, &it.author()].map(|name| files::name_key(&it.title, name));
            names.contains(&wanted) && !plain(title).trim().is_empty()
        })
    }

    /// The picture at an address of `Cover`.
    pub fn picture(&self, address: &str) -> Result<Vec<u8>> {
        let mut answer = self.agent.get(address).call()?;
        let body = answer.body_mut().with_config().limit(MAX_COVER);
        Ok(body.read_to_vec()?)
    }

    fn get<T: DeserializeOwned>(&self, path: &str, query: Option<&str>) -> Result<T> {
        let name = files::sha256(format!("{path}\n{}", query.unwrap_or("")).as_bytes());
        let file = self.cache.join(name + ".json");
        let kept = || serde_json::from_str(&fs::read_to_string(&file).ok()?).ok();
        let changed = fs::metadata(&file).and_then(|it| it.modified()).ok();
        let is_fresh = changed.is_some_and(|it| it.elapsed().unwrap_or_default() < FRESH);
        if is_fresh && let Some(kept) = kept() {
            return Ok(kept);
        }
        self.fetch(path, query, &file)
            .or_else(|error| kept().ok_or(error))
    }

    fn fetch<T: DeserializeOwned>(
        &self,
        path: &str,
        query: Option<&str>,
        file: &Path,
    ) -> Result<T> {
        let request = self.agent.get(format!("{ADDRESS}/api/v1/{path}"));
        let request = request.query_pairs(query.map(|query| ("q", query)));
        let mut answer = request.call().context("shlf.bid does not answer")?;
        let body = answer.body_mut().with_config().limit(MAX_ANSWER);
        let text = body.read_to_string()?;
        let parsed = serde_json::from_str(&text)?;
        fs::create_dir_all(&self.cache)?;
        fs::write(file, text)?;
        Ok(parsed)
    }
}
