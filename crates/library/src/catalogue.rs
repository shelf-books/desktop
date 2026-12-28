// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use crate::{files, folder::MAX_COVER, offline, shelf::plain};
use anyhow::{Context, Result, anyhow, ensure};
use reader::{
    Snapshot,
    views::{Error, Options},
};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;
use std::{
    collections::HashMap,
    fs,
    ops::Range,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, PoisonError, RwLock,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    thread,
    time::Duration,
};
use ureq::{Agent, tls::TlsConfig};

const ADDRESS: &str = "https://shlf.bid";
const DOWNLOADS: &str = "https://dl.shlf.bid";
const MAX_ANSWER: u64 = 16 * 1024 * 1024;

/// For 8 MiB, also over a slow connection.
const PATIENCE: Duration = Duration::from_secs(180);
const BROWSED: u32 = 100;
const FRESH: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// The cover as AVIF, 320 pixels wide.
pub(crate) fn cover_address(id: &str, language: &str) -> String {
    format!("{ADDRESS}/book/{id}/{language}/320.avif")
}

/// The books of shlf.bid: all of them if they were downloaded, else its answers, which
/// are kept on disk.
pub struct Catalogue {
    agent: Agent,
    cache: PathBuf,
    folder: PathBuf,
    /// Only one at a time writes to the folder.
    changing: Mutex<()>,
    offline: RwLock<Option<Arc<Snapshot>>>,
    is_online: Arc<AtomicBool>,
}

pub type Found = reader::views::Book;

#[derive(Deserialize)]
struct Page {
    results: Vec<Found>,
}

#[derive(Deserialize)]
struct IsbnMatch {
    book: Found,
}

pub fn author_of(found: &Found) -> String {
    let names: Vec<_> = found.authors.iter().map(|it| it.name.as_str()).collect();
    names.join(", ")
}

impl Catalogue {
    /// `cache` is a folder for answers that can be deleted at any time, `folder` the one
    /// for the whole catalogue. Nothing is loaded unless `is_online`.
    pub fn open(
        cache: PathBuf,
        folder: PathBuf,
        is_online: Arc<AtomicBool>,
    ) -> Catalogue {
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
        let offline = RwLock::new(offline::open(&folder).map(Arc::new));
        Catalogue {
            agent,
            cache,
            folder,
            changing: Mutex::default(),
            offline,
            is_online,
        }
    }

    /// Gives back what searches read, which can be more than a gigabyte.
    pub fn rest(&self) {
        if let Some(offline) = self.offline() {
            offline.books.release_memory();
        }
    }

    pub fn is_offline(&self) -> bool {
        self.offline().is_some()
    }

    /// Of the downloaded catalogue, like 2026-12-27.
    pub fn release(&self) -> Option<String> {
        Some(self.offline()?.books.release.clone())
    }

    /// Downloads the newest catalogue. Continues where it was stopped, by an error of
    /// `report`, which is told how many bytes are there and how many there will be.
    pub fn download(&self, report: &dyn Fn(u64, u64) -> Result<()>) -> Result<()> {
        let _changing = self.changing.lock();
        fs::create_dir_all(&self.folder)?;
        offline::download(&self.folder, &|name, range| self.load(name, range), report)?;
        let opened = offline::open(&self.folder).context("Cannot open the catalogue")?;
        self.replace(Some(opened));
        Ok(())
    }

    /// Deletes the downloaded catalogue, also an unfinished one.
    pub fn remove(&self) -> Result<()> {
        let _changing = self.changing.lock();
        self.replace(None);
        match self.folder.exists() {
            true => Ok(fs::remove_dir_all(&self.folder)?),
            false => Ok(()),
        }
    }

    pub fn search(&self, query: &str) -> Result<Vec<Found>> {
        if let Some(offline) = self.offline() {
            let found = offline.search(query, Options::default()).map_err(failure)?;
            return Ok(found.results);
        }
        Ok(self.get::<Page>("search", Some(query))?.results)
    }

    /// For the catalogue in the window: each book in `language` if there is one.
    pub fn browse(&self, query: &str, language: &str) -> Result<Vec<Found>> {
        let (all, translated) = thread::scope(|scope| {
            let translated = scope.spawn(|| self.many(query, Some(language)));
            (self.many(query, None), translated.join())
        });
        let translated = translated.map_err(|_| anyhow!("the search panicked"))??;
        // The catalogue knows best which book is meant, so its order stays.
        let mut others: HashMap<_, _> =
            translated.iter().map(|book| (book.id, book)).collect();
        let mut found: Vec<_> = all?
            .into_iter()
            .map(|book| others.remove(&book.id).cloned().unwrap_or(book))
            .collect();
        let rest = translated
            .iter()
            .filter(|book| others.contains_key(&book.id));
        found.extend(rest.cloned());
        Ok(found)
    }

    fn many(&self, query: &str, language: Option<&str>) -> Result<Vec<Found>> {
        if let Some(offline) = self.offline() {
            let options = Options {
                language,
                limit: Some(BROWSED),
                ..Options::default()
            };
            return Ok(offline.search(query, options).map_err(failure)?.results);
        }
        let language = language.map(|it| format!("&language={it}"));
        let language = language.unwrap_or_default();
        let path = format!("search?limit={BROWSED}{language}");
        Ok(self.get::<Page>(&path, Some(query))?.results)
    }

    pub fn isbn(&self, isbn: &str) -> Result<Found> {
        let isbn = files::isbn13(isbn).context("This is not an ISBN")?;
        if let Some(offline) = self.offline() {
            return Ok(offline.isbn(&isbn).map_err(failure)?.book);
        }
        Ok(self.get::<IsbnMatch>(&format!("isbn/{isbn}"), None)?.book)
    }

    /// All that is known about a book in a language, as the API describes it.
    pub fn work(&self, id: u32, language: &str) -> Result<Value> {
        if let Some(offline) = self.offline() {
            let language = Some(language);
            let options = Options {
                language,
                ..Options::default()
            };
            let work = offline.work(id, options).map_err(failure)?;
            return Ok(serde_json::to_value(work)?);
        }
        self.get(&format!("works/{id}?language={language}"), None)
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
                [first, &author_of(it)].map(|name| files::name_key(&it.title, name));
            names.contains(&wanted) && !plain(title).trim().is_empty()
        })
    }

    /// The picture at an address of `Cover`.
    pub fn picture(&self, address: &str) -> Result<Vec<u8>> {
        self.check_online()?;
        let mut answer = self.agent.get(address).call()?;
        let body = answer.body_mut().with_config().limit(MAX_COVER);
        Ok(body.read_to_vec()?)
    }

    fn offline(&self) -> Option<Arc<Snapshot>> {
        self.offline
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn replace(&self, snapshot: Option<Snapshot>) {
        let mut offline = self.offline.write().unwrap_or_else(PoisonError::into_inner);
        *offline = snapshot.map(Arc::new);
    }

    fn check_online(&self) -> Result<()> {
        ensure!(self.is_online.load(Relaxed), "The settings say offline");
        Ok(())
    }

    fn load(&self, name: &str, range: Option<Range<u64>>) -> Result<Vec<u8>> {
        self.check_online()?;
        let mut request = self.agent.get(format!("{DOWNLOADS}/{name}"));
        let mut size = MAX_ANSWER;
        if let Some(Range { start, end }) = range.clone() {
            request = request.header("Range", format!("bytes={start}-{}", end - 1));
            size = end - start;
        }
        let request = request.config().timeout_global(Some(PATIENCE)).build();
        let mut answer = request.call().context("dl.shlf.bid does not answer")?;
        let body = answer.body_mut().with_config().limit(size + 1);
        let bytes = body.read_to_vec()?;
        let is_complete = range.is_none() || bytes.len() as u64 == size;
        ensure!(is_complete, "dl.shlf.bid sent something else");
        Ok(bytes)
    }

    fn get<T: DeserializeOwned>(&self, path: &str, query: Option<&str>) -> Result<T> {
        self.check_online()?;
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

fn failure(error: Error) -> anyhow::Error {
    anyhow!(error.message)
}
