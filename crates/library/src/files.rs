// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use crate::{
    Catalogue, Fields, Found, Library,
    about::is_missing,
    author_of,
    catalogue::cover_address,
    change, fields,
    folder::{MAX_COVER, is_cover_address},
    follow, is_book,
    shelf::plain,
    tag,
};
use anyhow::{Context, Result, bail, ensure};
use formats::Content;
use rusqlite::{Connection, params};
use sanitize_filename::{Options, sanitize_with_options};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fmt,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::SystemTime,
};
use tempfile::NamedTempFile;
use walkdir::{DirEntry, WalkDir};

/// Of one file, as tags.
const MAX_SUBJECTS: usize = 8;
pub(crate) const MAX_BOOK: u64 = 512 * 1024 * 1024;
/// Most PDF, Word, text and HTML files in folders are no books.
const BOOKS: [&str; 7] = ["azw", "azw3", "cbz", "epub", "fb2", "fb2.zip", "mobi"];
/// Endings that the content cannot always tell apart.
const ALIKE: [&[&str]; 2] = [
    &["azw", "azw3", "mobi", "prc"],
    &["fb2", "htm", "html", "text", "txt", "xhtml"],
];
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

/// There is no picture, which stays so, unlike an error of the network.
#[derive(Debug)]
pub struct NoCover;

impl fmt::Display for NoCover {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("The book has no cover")
    }
}

impl std::error::Error for NoCover {}

/// The books of the library by the hash of their file and by title and author.
pub(crate) struct Known {
    pub files: HashMap<String, String>,
    names: HashMap<String, String>,
    pub same: HashMap<String, String>,
}

pub(crate) struct Source {
    pub path: PathBuf,
    pub hash: String,
    /// Else the file is used where it is.
    pub is_copied: bool,
    /// What it says about itself that the catalogue would know better.
    pub about: Fields,
}

impl Cover {
    pub fn load(&self, catalogue: &Catalogue) -> Result<Vec<u8>> {
        match self {
            Cover::Picture(path) => read(path, MAX_COVER),
            Cover::Online(address) => match catalogue.picture(address) {
                Err(error) if is_missing(&error) => bail!(NoCover),
                picture => picture,
            },
            Cover::Book(path) => {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                let book = formats::open(read(path, MAX_BOOK)?, &name)?;
                match (book.cover, book.content) {
                    (Some(cover), _) => Ok(cover),
                    (None, Content::Pages(pages)) => pages.cover(),
                    (None, Content::Text(_)) => bail!(NoCover),
                }
            }
        }
    }
}

/// The files, and all files of books inside of the folders.
pub fn find_books(paths: &[PathBuf]) -> Vec<PathBuf> {
    let is_book = |path: &Path| BOOKS.contains(&ending(path).as_str());
    // Such as the trash of a disk, or what a Mac leaves beside each file.
    let is_hidden = |entry: &DirEntry| {
        let name = entry.file_name().to_string_lossy();
        entry.depth() > 0 && (name.starts_with('.') || name == "$RECYCLE.BIN")
    };
    let entries = paths.iter().flat_map(|path| {
        let entries = WalkDir::new(path).into_iter();
        entries.filter_entry(|entry| !is_hidden(entry)).flatten()
    });
    let files = entries.filter(|entry| {
        let is_given = entry.depth() == 0;
        entry.file_type().is_file() && (is_given || is_book(entry.path()))
    });
    files.map(DirEntry::into_path).collect()
}

impl Library {
    /// All covers of a book, the best first. `language` is for a book that has none.
    pub fn covers(&self, item: &str, language: &str) -> Result<Vec<Cover>> {
        let book = self.store.item(item)?;
        let mut covers = Vec::new();

        // Both come from other devices, so they could be any path or address.
        let is_hex =
            |it: &&str| !it.is_empty() && it.bytes().all(|byte| byte.is_ascii_hexdigit());
        let chosen = text(&book, "cover").filter(is_hex);
        covers.extend(chosen.map(|hash| Cover::Picture(self.covers.join(hash))));
        let address = text(&book, "coverUrl").filter(|it| is_cover_address(it));
        covers.extend(address.map(|it| Cover::Online(it.into())));

        covers.extend(self.file(item)?.map(Cover::Book));
        if let Some(id) = item.strip_prefix("work:") {
            let language = text(&book, "language").unwrap_or(language);
            let language = language.split('-').next().filter(|it| !it.is_empty());
            let language = language.unwrap_or("en");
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
        let fields = self.store.item(book)?;
        let Some(hash) = text(&fields, "file") else {
            return Ok(None);
        };
        let path = self.search(hash)?;
        if let Some(path) = &path
            && !fields.contains_key("fileType")
        {
            // Without a time, so it never replaces the type of a newer file.
            let set = json!({ "fileType": ending(path) });
            self.store.set(vec![change(book, set, Some(0))])?;
        }
        Ok(path)
    }

    /// The book file or chosen cover with this hash, to send it to another device.
    pub fn find_file(&self, sha256: &str) -> Result<Option<PathBuf>> {
        if !is_hash(sha256) {
            return Ok(None);
        }

        let picture = self.covers.join(sha256);
        if picture.is_file() {
            return Ok(Some(picture));
        }
        if !self.texts("file")?.values().any(|hash| hash == sha256) {
            return Ok(None);
        }
        self.search(sha256)
    }

    /// The books whose chosen cover is not in the `picture_folder`, with its hash.
    pub fn missing_pictures(&self) -> Result<Vec<(String, String)>> {
        let removed = self.removed()?;
        let mut pictures = self.texts("cover")?;
        pictures.retain(|book, hash| {
            is_hash(hash) && !removed.contains(book) && !self.covers.join(hash).exists()
        });
        Ok(pictures.into_iter().collect())
    }

    /// The books whose file was never on this computer, with its hash. A file that was
    /// deleted here is not one of them, so it does not come back.
    pub fn missing_files(&self) -> Result<Vec<(String, String)>> {
        let (removed, same) = (self.removed()?, self.same()?);
        let mut files = self.texts("file")?;
        files.retain(|book, hash| {
            is_hash(hash) && !removed.contains(book) && follow(&same, book) == book
        });

        let missing = self.never_here(files.into_iter().collect())?;
        if missing.is_empty() {
            return Ok(missing);
        }
        self.scan()?;
        self.never_here(missing)
    }

    fn never_here(&self, files: Vec<(String, String)>) -> Result<Vec<(String, String)>> {
        let mut statement = self.files.prepare("SELECT 1 FROM files WHERE hash = ?")?;
        let mut missing = Vec::new();
        for (book, hash) in files {
            if !statement.exists([&hash])? {
                missing.push((book, hash));
            }
        }
        Ok(missing)
    }

    /// Moves the file of a book, which came from another device to `path`, into the
    /// folder of the library. Not a step for `undo`.
    pub fn receive(&self, book: &str, path: &Path) -> Result<PathBuf> {
        let is_outside = !path.canonicalize()?.starts_with(&self.books);
        ensure!(
            is_outside,
            "The file is already in the folder of the library"
        );

        let fields = self.store.item(book)?;
        let get = |name| text(&fields, name).unwrap_or_default();
        let bytes = read(path, MAX_BOOK)?;
        let hash = sha256(&bytes);
        ensure!(hash == get("file"), "This is not the file of the book");

        if self.located(&hash)?.is_none() {
            // The type can be missing, wrong or a path, so the content decides.
            let found = formats::ending(bytes)?;
            let named = get("fileType");
            let is_alike = |it: &&[&str]| it.contains(&found) && it.contains(&named);
            let ending = if ALIKE.iter().any(is_alike) {
                named
            } else {
                found
            };
            self.save(path, &hash, get("title"), get("author"), ending)?;
        }
        fs::remove_file(path)?;
        self.file(book)?.context("The file is gone")
    }

    fn search(&self, hash: &str) -> Result<Option<PathBuf>> {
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

    pub(crate) fn add_file(
        &mut self,
        known: &mut Known,
        path: &Path,
        find: Find,
    ) -> Result<String> {
        let bytes = read(path, MAX_BOOK)?;
        let hash = sha256(&bytes);
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let mut about = Fields::new();
        let mut has_cover = true;
        let book = match known.files.contains_key(&hash) {
            true => Fields::new(),
            false => {
                let book = formats::open(bytes, &name)?;
                has_cover =
                    book.cover.is_some() || matches!(book.content, Content::Pages(_));
                about.insert("series".into(), book.series.into());
                about.insert("volume".into(), book.volume.into());
                about.extend(subjects(&book.subjects));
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
            about,
        };
        let item = self.put(known, book, Some(source), None, find)?;
        // The catalogue can have a cover for all others.
        if !has_cover && item.starts_with("book:") {
            self.note_cover(&item, false)?;
        }
        Ok(item)
    }

    /// Records a book and fills only fields that are still empty if it is known.
    pub(crate) fn put(
        &mut self,
        known: &mut Known,
        mut book: Fields,
        mut source: Option<Source>,
        time: Option<i64>,
        find: Find,
    ) -> Result<String> {
        let hash = source.as_ref().map(|source| source.hash.clone());
        let item = self.item_for(known, &mut book, hash.as_deref(), find)?;

        if let Some(source) = source.as_mut().filter(|_| item.starts_with("book:")) {
            book.append(&mut source.about);
        }
        let old = self.store.item(&item)?;
        book.retain(|name, value| {
            !old.contains_key(name) && !value.is_null() && value != "" && value != 0
        });
        if !old.contains_key("added") {
            book.entry("added").or_insert(now()?.into());
        }
        if let Some(source) = &source
            && !old.contains_key("file")
        {
            book.insert("file".into(), source.hash.as_str().into());
            book.insert("fileType".into(), ending(&source.path).into());
        }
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
                book.insert("author".into(), author_of(&found).into());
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

        let ending = ending(&source.path);
        self.save(&path, &source.hash, title, author, &ending)
    }

    /// Copies a file to `Author/Title.ending`.
    fn save(
        &self,
        path: &Path,
        hash: &str,
        title: &str,
        author: &str,
        ending: &str,
    ) -> Result<()> {
        let folder = self.books.join(file_name(author));
        fs::create_dir_all(&folder)?;
        let (title, ending) = (file_name(title), file_name(ending));
        let mut file = NamedTempFile::new_in(&folder)?;
        io::copy(&mut File::open(path)?, &mut file)?;

        for number in 1.. {
            let name = match number {
                1 => format!("{title}.{ending}"),
                _ => format!("{title} ({number}).{ending}"),
            };
            let path = folder.join(name);
            match file.persist_noclobber(&path) {
                Ok(_) => return self.locate(&path, hash),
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

    /// Where the books of another library are, and its chosen covers.
    pub(crate) fn take_files(&self, other: &Library) -> Result<()> {
        let index = other.path.with_extension("files");
        let index = index
            .to_str()
            .context("The name of the folder is not text")?;
        self.files.execute("ATTACH ? AS other", [index])?;
        self.files.execute_batch(
            "INSERT OR IGNORE INTO files SELECT * FROM other.files;
             INSERT OR IGNORE INTO seen SELECT * FROM other.seen;
             DETACH other;",
        )?;
        copy_pictures(&other.covers, &self.covers)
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
         CREATE INDEX IF NOT EXISTS by_hash ON files (hash);
         CREATE TABLE IF NOT EXISTS about (
             item TEXT PRIMARY KEY, language TEXT, time INTEGER, about TEXT
         ) WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS tags (
             slug TEXT PRIMARY KEY, label TEXT, category TEXT
         ) WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS seen (path TEXT PRIMARY KEY) WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS uncovered (item TEXT PRIMARY KEY) WITHOUT ROWID;",
    )?;
    Ok(connection)
}

/// Copies the pictures that are missing there. Their names are their hashes.
pub(crate) fn copy_pictures(from: &Path, to: &Path) -> Result<()> {
    if !from.exists() {
        return Ok(());
    }
    fs::create_dir_all(to)?;
    for picture in fs::read_dir(from)? {
        let picture = picture?;
        let target = to.join(picture.file_name());
        if is_hash(&picture.file_name().to_string_lossy()) && !target.exists() {
            replace_file(&target, &read(&picture.path(), MAX_COVER)?)?;
        }
    }
    Ok(())
}

/// Writes a whole file or changes nothing.
pub fn replace_file(path: &Path, content: &[u8]) -> Result<()> {
    let folder = path.parent().context("The file has no folder")?;
    let mut new = NamedTempFile::new_in(folder)?;
    new.write_all(content)?;
    let new = new.into_temp_path().keep()?;
    // Not `persist`, which fails on Windows while another program reads the old file.
    let result = fs::rename(&new, path);
    if result.is_err() {
        _ = fs::remove_file(new);
    }
    Ok(result?)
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

/// Hashes come from other devices and become names of files.
fn is_hash(text: &str) -> bool {
    let is_digit = |byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
    text.len() == 64 && text.bytes().all(is_digit)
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

/// What `fileType` holds: the ending in lower case, such as `epub` or `fb2.zip`.
fn ending(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let name = name.to_lowercase();
    if name.ends_with(".fb2.zip") {
        return "fb2.zip".into();
    }
    let extension = Path::new(&name).extension().unwrap_or_default();
    extension.to_string_lossy().into_owned()
}

/// Size and time of the last change, to notice when a file is another one.
pub(crate) fn state(path: &Path) -> Option<(i64, i64)> {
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

/// The first few as tags. Long ones are descriptions, or codes of libraries.
fn subjects(subjects: &[String]) -> impl Iterator<Item = (String, Value)> {
    let short = subjects
        .iter()
        .filter(|it| (2..40).contains(&it.chars().count()));
    short.take(MAX_SUBJECTS).map(|subject| tag(subject))
}
