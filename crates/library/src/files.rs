// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use crate::{
    Catalogue, Fields, Found, Library,
    catalogue::cover_address,
    change, fields,
    folder::{MAX_COVER, is_cover_address},
    follow, is_book,
    shelf::plain,
};
use anyhow::{Context, Result, bail, ensure};
use formats::Content;
use rusqlite::{Connection, params};
use sanitize_filename::{Options, sanitize_with_options};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    time::SystemTime,
};
use tempfile::NamedTempFile;
use walkdir::{DirEntry, WalkDir};

pub(crate) const MAX_BOOK: u64 = 512 * 1024 * 1024;
/// Most text and HTML files in folders are no books.
const BOOKS: [&str; 8] = ["azw", "azw3", "cbz", "docx", "epub", "fb2", "mobi", "pdf"];
/// Windows allows 260 characters for the whole path.
const MAX_NAME: usize = 100;

/// Finds a book by ISBN, title and author, such as `Catalogue::find`.
pub type Find<'a> = &'a dyn Fn(&str, &str, &str) -> Option<Found>;

/// Where the picture of a book can come from.
pub enum Cover {
    Picture(PathBuf),
    Book(PathBuf),
    Online(String),
}

/// The books of the library by the hash of their file and by title and author.
pub(crate) struct Known {
    files: HashMap<String, String>,
    names: HashMap<String, String>,
    same: HashMap<String, String>,
}

pub(crate) struct Source {
    pub path: PathBuf,
    pub hash: String,
    /// Else the file is used where it is.
    pub is_copied: bool,
}

impl Cover {
    pub fn load(&self, catalogue: &Catalogue) -> Result<Vec<u8>> {
        match self {
            Cover::Picture(path) => read(path, MAX_COVER),
            Cover::Online(address) => catalogue.picture(address),
            Cover::Book(path) => {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                let book = formats::open(read(path, MAX_BOOK)?, &name)?;
                match (book.cover, book.content) {
                    (Some(cover), _) => Ok(cover),
                    (None, Content::Pages(pages)) => pages.cover(),
                    (None, Content::Text(_)) => bail!("The book has no cover"),
                }
            }
        }
    }
}

/// The files, and all files of books inside of the folders.
pub fn find_books(paths: &[PathBuf]) -> Vec<PathBuf> {
    let is_book = |path: &Path| {
        let extension = path.extension().unwrap_or_default();
        BOOKS.iter().any(|it| extension.eq_ignore_ascii_case(it))
    };
    let entries = paths.iter().flat_map(WalkDir::new).flatten();
    let files = entries.filter(|entry| {
        let is_given = entry.depth() == 0;
        entry.file_type().is_file() && (is_given || is_book(entry.path()))
    });
    files.map(DirEntry::into_path).collect()
}

impl Library {
    /// All covers of a book, the best first.
    pub fn covers(&self, item: &str) -> Result<Vec<Cover>> {
        let book = self.store.item(item)?;
        let mut covers = Vec::new();

        // Both come from other devices, so they could be any path or address.
        let is_hash = |it: &&str| it.bytes().all(|byte| byte.is_ascii_hexdigit());
        let chosen = text(&book, "cover").filter(is_hash);
        covers.extend(chosen.map(|hash| Cover::Picture(self.covers.join(hash))));
        let address = text(&book, "coverUrl").filter(|it| is_cover_address(it));
        covers.extend(address.map(|it| Cover::Online(it.into())));

        covers.extend(self.file(item)?.map(Cover::Book));
        if let Some(id) = item.strip_prefix("work:") {
            let language = text(&book, "language").unwrap_or("en");
            let language = language.split('-').next().unwrap_or_default();
            covers.push(Cover::Online(cover_address(id, language)));
        }
        Ok(covers)
    }

    /// Adds files as one step for `undo` and returns the book of each.
    pub fn add(&mut self, paths: &[PathBuf], find: Find) -> Result<Vec<Result<String>>> {
        let mut known = self.known()?;
        self.in_one_step(|library| {
            let added = paths
                .iter()
                .map(|path| library.add_file(&mut known, path, find));
            Ok(added.collect())
        })
    }

    /// The file of a book, also if it was moved or renamed inside the folder.
    pub fn file(&self, book: &str) -> Result<Option<PathBuf>> {
        let book = self.store.item(book)?;
        let Some(hash) = book.get("file").and_then(Value::as_str) else {
            return Ok(None);
        };
        if let Some(path) = self.located(hash)? {
            return Ok(Some(path));
        }
        self.scan()?;
        self.located(hash)
    }

    pub(crate) fn in_one_step<T>(
        &mut self,
        work: impl FnOnce(&mut Library) -> Result<T>,
    ) -> Result<T> {
        let start = self.undo.len();
        let result = work(self);
        let step: Vec<_> = self.undo.drain(start..).flatten().collect();
        if !step.is_empty() {
            self.undo.push(step);
        }
        result
    }

    pub(crate) fn known(&self) -> Result<Known> {
        let files = self.texts("file")?.into_iter();
        let authors = self.texts("author")?;
        let removed = self.removed()?;
        let mut names = HashMap::new();
        for (item, title) in self.texts("title")? {
            if !is_book(&item) {
                continue;
            }
            let author = authors.get(&item).map_or("", String::as_str);
            let key = name_key(&title, author);
            if removed.contains(&item) {
                names.entry(key).or_insert(item);
            } else {
                names.insert(key, item);
            }
        }
        Ok(Known {
            files: files.map(|(item, hash)| (hash, item)).collect(),
            names,
            same: self.same()?,
        })
    }

    fn add_file(&mut self, known: &mut Known, path: &Path, find: Find) -> Result<String> {
        let bytes = read(path, MAX_BOOK)?;
        let hash = sha256(&bytes);
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let book = match known.files.contains_key(&hash) {
            true => Fields::new(),
            false => {
                let book = formats::open(bytes, &name)?;
                fields(json!({
                    "title": book.title,
                    "author": book.author,
                    "language": book.language,
                    "isbn": isbn13(&book.isbn),
                }))
            }
        };
        let source = Source {
            path: path.into(),
            hash,
            is_copied: true,
        };
        self.put(known, book, Some(source), None, find)
    }

    /// Records a book and fills only fields that are still empty if it is known.
    pub(crate) fn put(
        &mut self,
        known: &mut Known,
        mut book: Fields,
        source: Option<Source>,
        time: Option<i64>,
        find: Find,
    ) -> Result<String> {
        let hash = source.as_ref().map(|source| source.hash.clone());
        let item = self.item_for(known, &mut book, hash.as_deref(), find)?;

        let old = self.store.item(&item)?;
        if let Some(hash) = &hash {
            book.insert("file".into(), hash.as_str().into());
        }
        book.entry("added").or_insert(now()?.into());
        book.retain(|name, value| {
            !old.contains_key(name) && !value.is_null() && value != "" && value != 0
        });
        // An old time would lose against the time it was removed.
        let is_removed = old.contains_key("removed");
        let time = time.filter(|_| !is_removed);
        if is_removed {
            book.insert("removed".into(), Value::Null);
        }

        let text = |name| text(&book, name).or(text(&old, name)).unwrap_or_default();
        let (title, author) = (text("title").to_owned(), text("author").to_owned());
        if let Some(source) = source {
            self.keep(&source, &title, &author)?;
        }
        self.change(vec![change(&item, book.into(), time)])?;

        known.names.insert(name_key(&title, &author), item.clone());
        known.files.extend(hash.map(|hash| (hash, item.clone())));
        Ok(item)
    }

    fn item_for(
        &self,
        known: &Known,
        book: &mut Fields,
        hash: Option<&str>,
        find: Find,
    ) -> Result<String> {
        if let Some(item) = hash.and_then(|hash| known.files.get(hash)) {
            return Ok(follow(&known.same, item).into());
        }

        let get = |name| text(book, name).unwrap_or_default().to_owned();
        let (title, author) = (get("title"), get("author"));
        if let Some(found) = find(&get("isbn"), &title, &author) {
            let item = format!("work:{}", found.id);
            let item = follow(&known.same, &item);
            if self.fits(item, hash)? {
                book.insert("title".into(), found.title.as_str().into());
                book.insert("author".into(), found.author().into());
                return Ok(item.into());
            }
        }
        if let Some(item) = known.names.get(&name_key(&title, &author)) {
            let item = follow(&known.same, item);
            if self.fits(item, hash)? {
                return Ok(item.into());
            }
        }

        let mut number = match hash {
            Some(hash) => u32::from_str_radix(&hash[..8], 16)?,
            None => java_hash(&format!("{title}{author}")),
        };
        number = (number & 0x7FFF_FFFF) + 1;
        while self
            .store
            .item(&format!("book:{number}"))?
            .contains_key("title")
        {
            number = number % (1 << 31) + 1;
        }
        Ok(format!("book:{number}"))
    }

    /// Whether the book has no other file.
    fn fits(&self, item: &str, hash: Option<&str>) -> Result<bool> {
        let book = self.store.item(item)?;
        let file = text(&book, "file");
        Ok(hash.is_none() || file.is_none() || file == hash)
    }

    fn keep(&self, source: &Source, title: &str, author: &str) -> Result<()> {
        if self.located(&source.hash)?.is_some() {
            return Ok(());
        }
        let path = source.path.canonicalize()?;
        if !source.is_copied || path.starts_with(&self.books) {
            return self.locate(&path, &source.hash);
        }

        let folder = self.books.join(file_name(author));
        fs::create_dir_all(&folder)?;
        let extension = path.extension().unwrap_or_default().to_string_lossy();
        let extension = file_name(&extension.to_lowercase());
        let title = file_name(title);
        let mut file = NamedTempFile::new_in(&folder)?;
        io::copy(&mut File::open(&path)?, &mut file)?;

        for number in 1.. {
            let name = match number {
                1 => format!("{title}.{extension}"),
                _ => format!("{title} ({number}).{extension}"),
            };
            let path = folder.join(name);
            match file.persist_noclobber(&path) {
                Ok(_) => return self.locate(&path, &source.hash),
                Err(error) if path.exists() => file = error.file,
                Err(error) => return Err(error.error.into()),
            }
        }
        unreachable!("the loop has no end")
    }

    /// Looks for files that are new, changed or moved in the folder of the library.
    fn scan(&self) -> Result<()> {
        let mut statement = self.files.prepare(
            "SELECT 1 FROM files WHERE path = ? AND size = ? AND modified = ?",
        )?;
        for entry in WalkDir::new(&self.books).into_iter().flatten() {
            let path = entry.path();
            let (Some(name), Some((size, modified))) = (path.to_str(), state(path))
            else {
                continue;
            };
            let is_file = entry.file_type().is_file();
            if !is_file || statement.exists(params![name, size, modified])? {
                continue;
            }
            if let Ok(bytes) = read(path, MAX_BOOK) {
                self.locate(path, &sha256(&bytes))?;
            }
        }
        Ok(())
    }

    fn locate(&self, path: &Path, hash: &str) -> Result<()> {
        let name = path.to_str().context("The name of the file is not text")?;
        let (size, modified) = state(path).context("The file is gone")?;
        self.files.execute(
            "INSERT OR REPLACE INTO files VALUES (?, ?, ?, ?)",
            params![name, hash, size, modified],
        )?;
        Ok(())
    }

    fn located(&self, hash: &str) -> Result<Option<PathBuf>> {
        let mut statement = self
            .files
            .prepare_cached("SELECT path, size, modified FROM files WHERE hash = ?")?;
        let mut rows = statement.query([hash])?;
        while let Some(row) = rows.next()? {
            let path = PathBuf::from(row.get::<_, String>(0)?);
            if state(&path) == Some((row.get(1)?, row.get(2)?)) {
                return Ok(Some(path));
            }
        }
        Ok(None)
    }
}

pub(crate) fn open_index(path: &Path) -> Result<Connection> {
    let connection = Connection::open(path)?;
    connection.execute_batch(
        "CREATE TABLE IF NOT EXISTS files (
             path TEXT PRIMARY KEY, hash TEXT, size INTEGER, modified INTEGER
         ) WITHOUT ROWID;
         CREATE INDEX IF NOT EXISTS by_hash ON files (hash);",
    )?;
    Ok(connection)
}

pub(crate) fn read(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)?.take(limit + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= limit, "The file is too large");
    Ok(bytes)
}

pub(crate) fn sha256(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

pub(crate) fn text<'a>(book: &'a Fields, name: &str) -> Option<&'a str> {
    book.get(name).and_then(Value::as_str)
}

pub(crate) fn now() -> Result<i64> {
    Ok(SystemTime::UNIX_EPOCH.elapsed()?.as_millis() as i64)
}

/// The same for `Ende, Michael` and `Michael Ende`.
pub(crate) fn name_key(title: &str, author: &str) -> String {
    let author = plain(author).replace(',', " ");
    let mut names: Vec<_> = author.split_whitespace().collect();
    names.sort_unstable();
    format!("{}\n{}", plain(title).trim(), names.join(" "))
}

/// The ISBN with 13 digits if the number is valid.
pub(crate) fn isbn13(text: &str) -> Option<String> {
    let text = text.replace(|it: char| !it.is_ascii_alphanumeric(), "");
    let start = match text.len() {
        10 => format!("978{}", &text[..9]),
        13 if text.starts_with("978") || text.starts_with("979") => text[..12].into(),
        _ => return None,
    };
    let digits: Option<Vec<_>> = start.chars().map(|it| it.to_digit(10)).collect();
    let weighted = digits?.into_iter().zip([1, 3].into_iter().cycle());
    let sum: u32 = weighted.map(|(digit, weight)| digit * weight).sum();
    let isbn = format!("{start}{}", (10 - sum % 10) % 10);
    (text.len() == 10 || isbn == text).then_some(isbn)
}

/// A name that is valid on every system and never leads to another folder.
fn file_name(text: &str) -> String {
    let is_edge = |it: char| it == '.' || it.is_whitespace();
    let text = text.trim_matches(is_edge);
    let text = text[..text.floor_char_boundary(MAX_NAME)].trim_end_matches(is_edge);
    let options = Options {
        windows: true,
        truncate: true,
        replacement: "_",
    };
    match sanitize_with_options(text, options) {
        name if name.is_empty() => "Unknown".into(),
        name => name,
    }
}

/// Size and time of the last change, to notice when a file is another one.
fn state(path: &Path) -> Option<(i64, i64)> {
    let metadata = fs::metadata(path).ok()?;
    let modified = metadata.modified().ok()?;
    let modified = modified.duration_since(SystemTime::UNIX_EPOCH).ok()?;
    Some((metadata.len() as i64, modified.as_nanos() as i64))
}

/// `String.hashCode()` of Java, which gives books without a file their number on Android.
fn java_hash(text: &str) -> u32 {
    let add = |hash: u32, unit| hash.wrapping_mul(31).wrapping_add(u32::from(unit));
    text.encode_utf16().fold(0, add)
}
