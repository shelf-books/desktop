// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use crate::{Kind, Tag, files, folder::MAX_COVER, offline, shelf, shelf::plain};
use anyhow::{Context, Result, anyhow, ensure};
use reader::{
    Snapshot,
    views::{Error, Options, Sort, Suggested},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, HashMap},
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

/// Which books of the catalogue are looked for.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Wanted {
    pub query: String,
    /// Places as in `Kind`. One language and decade count, and all tags.
    pub places: BTreeSet<String>,
    /// The number of the author or series among the places, if it is known.
    pub id: Option<u32>,
    /// `popular`, `newest`, `rating` or `title`.
    pub sort: &'static str,
}

impl Wanted {
    fn values(&self, kind: Kind) -> Vec<&str> {
        let places = self.places.iter().filter_map(|place| Kind::of(place));
        places.filter(|it| it.0 == kind).map(|it| it.1).collect()
    }

    fn tags(&self) -> String {
        [self.values(Kind::Category), self.values(Kind::Tag)]
            .concat()
            .join(",")
    }

    fn years(&self) -> Option<(u32, u32)> {
        let first: u32 = self.values(Kind::Decade).first()?.parse().ok()?;
        Some((first, first + 9))
    }
}

#[derive(Deserialize)]
struct Page {
    results: Vec<Found>,
}

#[derive(Deserialize)]
struct IsbnMatch {
    book: Found,
}

#[derive(Deserialize)]
struct Suggestions {
    results: Vec<Suggested>,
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

    /// For the catalogue in the window: each book in `language` if there is one, unless
    /// another language is wanted.
    pub fn browse(&self, wanted: &Wanted, language: &str) -> Result<Vec<Found>> {
        let number = |kind| match wanted.values(kind).first() {
            Some(name) => self.number(kind, name, wanted.id).map(Some),
            None => Ok(None),
        };
        if let Some(id) = number(Kind::Series)? {
            return self.volumes(id, language);
        }
        let wanted = &Wanted {
            id: number(Kind::Author)?,
            ..wanted.clone()
        };
        if let Some(chosen) = wanted.values(Kind::Language).first() {
            return self.many(wanted, Some(chosen));
        }
        let (all, translated) = thread::scope(|scope| {
            let translated = scope.spawn(|| self.many(wanted, Some(language)));
            (self.many(wanted, None), translated.join())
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

    fn many(&self, wanted: &Wanted, language: Option<&str>) -> Result<Vec<Found>> {
        let (tags, years) = (wanted.tags(), wanted.years());
        if let Some(offline) = self.offline() {
            let options = Options {
                language,
                tag: Some(&tags).filter(|it| !it.is_empty()).map(String::as_str),
                year_from: years.map(|it| it.0),
                year_to: years.map(|it| it.1),
                sort: match wanted.sort {
                    "newest" => Some(Sort::Newest),
                    "rating" => Some(Sort::Rating),
                    "title" => Some(Sort::Title),
                    _ => None,
                },
                limit: Some(BROWSED),
                ..Options::default()
            };
            let found = match wanted.id {
                Some(author) => offline.author_works(author, options),
                None => offline.search(&wanted.query, options),
            };
            return Ok(found.map_err(failure)?.results);
        }
        let mut path = match wanted.id {
            Some(author) => format!("authors/{author}/works?limit={BROWSED}"),
            None => format!("search?limit={BROWSED}"),
        };
        if let Some(language) = language {
            path += &format!("&language={language}");
        }
        if !tags.is_empty() {
            path += &format!("&tag={tags}");
        }
        if let Some((from, to)) = years {
            path += &format!("&year_from={from}&year_to={to}");
        }
        if !["", "popular"].contains(&wanted.sort) {
            path += &format!("&sort={}", wanted.sort);
        }
        let query = wanted.id.is_none().then_some(wanted.query.as_str());
        Ok(self.get::<Page>(&path, query)?.results)
    }

    /// The books of a series in their order.
    fn volumes(&self, id: u32, language: &str) -> Result<Vec<Found>> {
        let mut series = self.series(id, language)?;
        Ok(serde_json::from_value(series["works"].take())?)
    }

    /// A series with all its books, as the API describes it.
    pub fn series(&self, id: u32, language: &str) -> Result<Value> {
        self.view(
            |offline, options| offline.series(id, options),
            &format!("series/{id}"),
            language,
        )
    }

    /// All that is known about an author, as the API describes it.
    pub fn author(&self, id: u32, language: &str) -> Result<Value> {
        self.view(
            |offline, options| offline.author(id, options),
            &format!("authors/{id}"),
            language,
        )
    }

    /// The number of an author or a series, which is looked up if it is not `known`.
    pub fn number(&self, kind: Kind, name: &str, known: Option<u32>) -> Result<u32> {
        if let Some(id) = known {
            return Ok(id);
        }
        let found = self.named(kind, name)?;
        let same = |it: &&Value| plain(it["name"].as_str().unwrap_or("")) == plain(name);
        let id = found.iter().find(same).and_then(|it| it["id"].as_u64());
        let id = id.with_context(|| format!("The catalogue does not know {name}"))?;
        Ok(id.try_into()?)
    }

    /// The authors, series, tags and so on of the catalogue that fit `query`.
    pub fn values(
        &self,
        kind: Kind,
        query: &str,
        language: &str,
    ) -> Result<Vec<shelf::Value>> {
        let all = match kind {
            Kind::Author | Kind::Series if query.trim().is_empty() => Vec::new(),
            Kind::Author | Kind::Series => self.named(kind, query)?,
            Kind::Category | Kind::Tag => self.all_tags(language)?,
            Kind::Language => self.languages()?,
            Kind::Decade => {
                let decades = (190..=202).rev().map(|it| (it * 10).to_string());
                decades.map(|it| json!({ "name": it })).collect()
            }
            Kind::Rating | Kind::Shelf | Kind::Length => Vec::new(),
            Kind::Finished | Kind::Reading | Kind::Care => Vec::new(),
        };
        let is_named = matches!(kind, Kind::Author | Kind::Series);
        let query = plain(query.trim());
        let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
        let values = all.into_iter().filter_map(|it| {
            let category = it["category"].as_str();
            let is_category = category.is_some_and(|it| it != "theme");
            if category.is_some() && is_category != (kind == Kind::Category) {
                return None;
            }
            let label = text(it.get("label").unwrap_or(&it["name"]));
            let value = it.get("slug").or(it.get("language").filter(|_| !is_named));
            let count = it.get("work_count").or(it.get("volumes"));
            let is_wanted = is_named || plain(&label).contains(&query);
            is_wanted.then(|| shelf::Value {
                kind,
                value: value.map_or(label.clone(), text),
                label,
                count: count.and_then(Value::as_u64).unwrap_or(0) as usize,
                read: 0,
                id: it["id"].as_u64().and_then(|id| id.try_into().ok()),
            })
        });
        Ok(values.collect())
    }

    fn languages(&self) -> Result<Vec<Value>> {
        if let Some(offline) = self.offline() {
            return Ok(serde_json::from_value(json!(offline.languages()))?);
        }
        let mut found: Value = self.get("languages", None)?;
        Ok(serde_json::from_value(found["results"].take())?)
    }

    /// Authors or series by their name, as the API describes them.
    fn named(&self, kind: Kind, name: &str) -> Result<Vec<Value>> {
        let path = match kind {
            Kind::Author => "authors",
            _ => "series",
        };
        if let Some(offline) = self.offline() {
            let options = Options::default();
            let found = match kind {
                Kind::Author => serde_json::to_value(
                    offline.search_authors(name, options).map_err(failure)?,
                ),
                _ => serde_json::to_value(
                    offline.search_series(name, options).map_err(failure)?,
                ),
            };
            return Ok(serde_json::from_value(found?["results"].take())?);
        }
        let mut found: Value = self.get(path, Some(name))?;
        Ok(serde_json::from_value(found["results"].take())?)
    }

    /// All tags with their category, by their slug.
    pub fn tags(&self, language: &str) -> Result<HashMap<String, Tag>> {
        let tags = self.all_tags(language)?;
        let tags = serde_json::from_value::<Vec<Tag>>(tags.into())?.into_iter();
        Ok(tags.map(|tag| (tag.slug.clone(), tag)).collect())
    }

    fn all_tags(&self, language: &str) -> Result<Vec<Value>> {
        let mut tags = match self.offline() {
            Some(offline) => {
                let options = Options {
                    language: Some(language),
                    ..Options::default()
                };
                json!({ "results": offline.tags(options).map_err(failure)? })
            }
            None => self.get(&format!("tags?language={language}"), None)?,
        };
        Ok(serde_json::from_value(tags["results"].take())?)
    }

    /// Books and authors for the letters typed so far, as the API describes them.
    pub fn suggest(&self, query: &str) -> Result<Vec<Value>> {
        if let Some(offline) = self.offline() {
            let found = offline
                .suggest(query, Options::default())
                .map_err(failure)?;
            return Ok(serde_json::from_value(serde_json::to_value(found)?)?);
        }
        let mut found: Value = self.get("suggest", Some(query))?;
        Ok(serde_json::from_value(found["results"].take())?)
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
        self.view(
            |offline, options| offline.work(id, options),
            &format!("works/{id}"),
            language,
        )
    }

    fn view<T: Serialize>(
        &self,
        read: impl FnOnce(&Snapshot, Options) -> Result<T, Error>,
        path: &str,
        language: &str,
    ) -> Result<Value> {
        if let Some(offline) = self.offline() {
            let options = Options {
                language: Some(language),
                ..Options::default()
            };
            return Ok(serde_json::to_value(
                read(&offline, options).map_err(failure)?,
            )?);
        }
        self.get(&format!("{path}?language={language}"), None)
    }

    /// What shlf.bid suggests to readers of one book.
    pub(crate) fn suggested(&self, id: u32, language: &str) -> Result<Vec<Suggested>> {
        let path = format!("recommend?ids={id}&language={language}");
        Ok(self.get::<Suggestions>(&path, None)?.results)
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

    pub(crate) fn offline(&self) -> Option<Arc<Snapshot>> {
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
