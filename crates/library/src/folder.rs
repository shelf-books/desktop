// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

//! Exchanges the library with Shelf for Android through a shared folder. Each device
//! writes one file with all its books and reads those of the others.
//!
//! Positions and highlights are only read: Android counts sections in its own way. The
//! file must also not have `edited`, or Android would delete what it lacks.

use crate::{
    Fields, Library, Timed, change, fields,
    files::{read, sha256},
    follow, list,
};
use anyhow::{Result, ensure};
use jiff::civil::Date;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    io::Write,
    path::Path,
};
use sync::Change;
use tempfile::NamedTempFile;
use unicode_normalization::UnicodeNormalization;

const MAX_FILE: u64 = 64 * 1024 * 1024;
pub(crate) const MAX_COVER: u64 = 16 * 1024 * 1024;

const TEXTS: [&str; 6] = ["title", "author", "language", "isbn", "review", "notes"];
/// Android refuses a whole file if one number is too large for it.
const NUMBERS: [(&str, i64); 5] = [
    ("rating", 5),
    ("page", i32::MAX as i64),
    ("added", i64::MAX),
    ("started", i64::MAX),
    ("finished", i64::MAX),
];
const LENT: [&str; 2] = ["lentTo", "lentOn"];
const SHELVES: [&str; 4] = ["Reading", "Want", "Read", "Abandoned"];
const FORMATS: [&str; 3] = ["Paper", "Ebook", "Audiobook"];
const PREFIXES: [&str; 3] = ["list:", "format:", "read:"];
const WORD_FIELDS: [&str; 7] = [
    "word",
    "sentence",
    "definition",
    "title",
    "added",
    "step",
    "dueDay",
];
const COVER_HOSTS: [&str; 5] = [
    "https://covers.openlibrary.org/",
    "https://portal.dnb.de/",
    "https://www.digar.ee/",
    "https://bookbites-prod-se.covers.bookbites.com/",
    "https://shlf.bid/",
];

/// The file of another device. Books are numbers, below 0 outside the catalogue.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Backup {
    entries: Vec<Entry>,
    words: Vec<Word>,
    progress: HashMap<i32, Progress>,
    bookmarks: HashMap<i32, Vec<Fields>>,
    highlights: HashMap<i32, Vec<Fields>>,
    edited: HashMap<i32, i64>,
    activity: HashMap<String, i64>,
    dismissed: HashSet<i32>,
    removed: HashMap<i32, i64>,
    covers: HashMap<i32, Cover>,
    linked: BTreeMap<i32, i32>,
}

#[derive(Deserialize)]
struct Entry {
    work: i32,
    updated: i64,
    #[serde(flatten)]
    fields: Fields,
}

#[derive(Deserialize)]
struct Word {
    word: String,
    language: String,
    #[serde(default)]
    updated: i64,
    #[serde(default)]
    work: i32,
    #[serde(flatten)]
    fields: Fields,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Progress {
    file: String,
    page: i64,
    pages: i64,
    read: Option<f64>,
    as_text: bool,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Cover {
    image: String,
    time: i64,
}

/// How a highlight or bookmark of Android becomes an item.
struct Mark {
    kind: &'static str,
    /// What its id is made of, after the book.
    id: &'static [&'static str],
    fields: &'static [&'static str],
    text: &'static str,
    position: &'static str,
}

const HIGHLIGHT: Mark = Mark {
    kind: "highlight",
    id: &["section", "start", "end", "text"],
    fields: &["text", "note", "color", "chapter", "created"],
    text: "text",
    position: "start",
};
const BOOKMARK: Mark = Mark {
    kind: "bookmark",
    id: &["section", "offset"],
    fields: &["excerpt"],
    text: "excerpt",
    position: "position",
};

type Items = BTreeMap<String, Timed>;
type Same = HashMap<String, String>;

impl Library {
    /// Takes over what other devices wrote into the folder and writes the own file.
    /// Returns the names of files that cannot be read, such as half copied ones.
    pub fn sync_folder(&mut self, folder: &Path) -> Result<Vec<String>> {
        let own = format!("shelf-sync-{}.json", self.device);
        ensure!(is_sync_file(&own), "Android ignores this name of a device");

        let mut peers = Vec::new();
        let mut unreadable = Vec::new();
        for entry in fs::read_dir(folder)? {
            let name = entry?.file_name().to_string_lossy().into_owned();
            if name == own || !is_sync_file(&name) {
                continue;
            }
            match read_backup(&folder.join(&name)) {
                Ok(peer) => peers.push(peer),
                Err(_) => unreadable.push(name),
            }
        }

        self.take_links(&peers)?;
        let all = self.everything()?;
        let same = self.same()?;
        let mut changes = book_changes(&all, &same, &peers);
        changes.extend(word_changes(&all, &same, &peers));
        changes.extend(reading_changes(&all, &same, &peers));
        changes.extend(day_changes(&all, &peers));
        changes.extend(self.cover_changes(&all, &same, &peers, folder)?);
        self.store.set(changes)?;

        let text = backup(&self.everything()?).to_string();
        let path = folder.join(own);
        if fs::read(&path).ok().as_deref() != Some(text.as_bytes()) {
            let mut file = NamedTempFile::new_in(folder)?;
            file.write_all(text.as_bytes())?;
            file.persist(path)?;
        }
        Ok(unreadable)
    }

    fn take_links(&self, peers: &[Backup]) -> Result<()> {
        let all = self.everything()?;
        for peer in peers {
            for (work, into) in &peer.linked {
                let (Some(book), Some(into)) = (item_of(*work), item_of(*into)) else {
                    continue;
                };
                if self.store.item(&book)?.contains_key("same") {
                    continue;
                }
                let time = peer.removed.get(work).copied().unwrap_or(0);
                self.store
                    .set(self.merged(&all, &book, &into, Some(time))?)?;
            }
        }
        Ok(())
    }

    fn cover_changes(
        &self,
        all: &Items,
        same: &Same,
        peers: &[Backup],
        folder: &Path,
    ) -> Result<Vec<Change>> {
        let mut newest = HashMap::new();
        for (work, cover) in peers.iter().flat_map(|peer| &peer.covers) {
            keep_newest(&mut newest, book_of(same, *work), cover.time, cover);
        }

        let mut changes = Vec::new();
        for (book, (time, cover)) in newest {
            if time <= latest(all.get(&book), |name| name.starts_with("cover")) {
                continue;
            }
            let set = if cover.image.is_empty() {
                json!({ "cover": null, "coverUrl": null })
            } else if is_cover_address(&cover.image) {
                json!({ "cover": null, "coverUrl": cover.image })
            } else if let Some(picture) = shared_cover(folder, &cover.image) {
                let hash = sha256(&picture);
                fs::create_dir_all(&self.covers)?;
                fs::write(self.covers.join(&hash), picture)?;
                json!({ "cover": hash, "coverUrl": null })
            } else {
                continue;
            };
            changes.push(change(&book, set, Some(time)));
        }
        Ok(changes)
    }
}

fn read_backup(path: &Path) -> Result<Backup> {
    Ok(serde_json::from_slice(&read(path, MAX_FILE)?)?)
}

fn is_sync_file(name: &str) -> bool {
    let device = name.strip_prefix("shelf-sync-");
    let device = device.and_then(|it| it.strip_suffix(".json"));
    let is_word = |it: u8| it.is_ascii_alphanumeric() || it == b'_';
    device.is_some_and(|it| !it.is_empty() && it.bytes().all(is_word))
}

pub(crate) fn is_cover_address(address: &str) -> bool {
    COVER_HOSTS.iter().any(|host| address.starts_with(host))
}

fn shared_cover(folder: &Path, image: &str) -> Option<Vec<u8>> {
    let (work, cover) = image.split_once("-cover-")?;
    let (work, cover): (i32, u32) = (work.parse().ok()?, cover.parse().ok()?);
    let name = format!("shelf-cover-{work}-cover-{cover}");
    read(&folder.join(name), MAX_COVER).ok()
}

fn item_of(work: i32) -> Option<String> {
    match work {
        0 => None,
        1.. => Some(format!("work:{work}")),
        _ => Some(format!("book:{}", work.unsigned_abs())),
    }
}

/// None for numbers Android cannot read.
fn work_of(item: &str) -> Option<i32> {
    let (kind, number) = item.split_once(':')?;
    let number: i64 = number.parse().ok()?;
    match kind {
        "work" => number.try_into().ok(),
        "book" => number.checked_neg()?.try_into().ok(),
        _ => None,
    }
}

fn book_of(same: &Same, work: i32) -> Option<String> {
    item_of(work).map(|item| follow(same, &item).into())
}

fn keep_newest<T>(
    newest: &mut HashMap<String, (i64, T)>,
    item: Option<String>,
    time: i64,
    value: T,
) {
    let Some(item) = item else {
        return;
    };
    if newest.get(&item).is_none_or(|(known, _)| time > *known) {
        newest.insert(item, (time, value));
    }
}

fn latest(fields: Option<&Timed>, is_counted: impl Fn(&str) -> bool) -> i64 {
    let fields = fields.into_iter().flatten();
    let times = fields.filter(|(name, _)| is_counted(name));
    times.map(|(_, (time, _))| *time).max().unwrap_or(0)
}

fn value<'a>(fields: Option<&'a Timed>, name: &str) -> &'a Value {
    let field = fields.and_then(|fields| fields.get(name));
    field.map_or(&Value::Null, |(_, value)| value)
}

/// Whether Android has this field in the entry of a book, which has one time for all.
fn is_in_entry(name: &str) -> bool {
    TEXTS.contains(&name)
        || NUMBERS.iter().any(|(number, _)| *number == name)
        || LENT.contains(&name)
        || PREFIXES.iter().any(|prefix| name.starts_with(prefix))
        || ["shelf", "removed", "folder"].contains(&name)
}

/// The newest entry of a book replaces it as a whole, also what is empty there.
fn book_changes(all: &Items, same: &Same, peers: &[Backup]) -> Vec<Change> {
    let mut newest = HashMap::new();
    // First, so a removal wins if an entry has the same time.
    for (work, time) in peers.iter().flat_map(|peer| &peer.removed) {
        keep_newest(&mut newest, item_of(*work), *time, None);
    }
    for entry in peers.iter().flat_map(|peer| &peer.entries) {
        let book = book_of(same, entry.work);
        keep_newest(&mut newest, book, entry.updated, Some(entry));
    }

    let mut changes = Vec::new();
    for (book, (time, entry)) in newest {
        let known = all.get(&book);
        if time > latest(known, is_in_entry) {
            let set = match entry {
                Some(entry) => entry_fields(entry, known),
                None => fields(json!({ "removed": true })),
            };
            changes.push(change(&book, set.into(), Some(time)));
        }
    }

    let dismissed = peers.iter().flat_map(|peer| &peer.dismissed);
    let dismissed = dismissed.filter_map(|work| book_of(same, *work));
    changes.extend(
        dismissed.map(|book| change(&book, json!({ "dismissed": true }), Some(0))),
    );
    changes
}

fn entry_fields(entry: &Entry, known: Option<&Timed>) -> Fields {
    let mut rest = entry.fields.clone();
    let mut set = Map::new();
    let old = known.into_iter().flatten().map(|(name, _)| name);
    for name in old.filter(|name| PREFIXES.iter().any(|it| name.starts_with(it))) {
        set.insert(name.clone(), Value::Null);
    }

    let mut take = |name: &str| rest.remove(name).unwrap_or_default();
    for name in TEXTS {
        let text = Some(take(name)).filter(|it| it.is_string() && it != "");
        set.insert(name.into(), text.into());
    }
    for (name, _) in NUMBERS {
        let number = take(name).as_i64().filter(|number| *number > 0);
        set.insert(name.into(), number.into());
    }
    let shelf = take("shelf");
    let is_shelf = SHELVES.iter().any(|it| shelf == **it);
    set.insert("shelf".into(), is_shelf.then_some(shelf).into());

    let lists = take("lists");
    let lists = lists.as_array().into_iter().flatten();
    set.extend(lists.filter_map(Value::as_str).map(list));
    let formats = take("formats");
    for format in FORMATS {
        if formats
            .as_array()
            .is_some_and(|it| it.contains(&format.into()))
        {
            set.insert(format!("format:{format}"), true.into());
        }
    }
    let reads = take("pastReads");
    for read in reads.as_array().into_iter().flatten() {
        if let Some(finished) = read["finished"].as_i64() {
            let started = read["started"].as_i64().unwrap_or(0);
            set.insert(format!("read:{finished}"), started.into());
        }
    }

    // A name that was only written here is not in the folder, so it is not missing there.
    let old = value(known, "folder");
    for name in LENT {
        let new = rest.get(name).unwrap_or(&Value::Null);
        if new != &old[name] {
            set.insert(name.into(), new.clone());
        }
    }
    set.insert("folder".into(), some_fields(rest));
    set.insert("removed".into(), Value::Null);
    set
}

/// What only Android knows, kept to give it back.
fn some_fields(fields: Fields) -> Value {
    match fields.is_empty() {
        true => Value::Null,
        false => fields.into(),
    }
}

fn word_changes(all: &Items, same: &Same, peers: &[Backup]) -> Vec<Change> {
    let mut newest = HashMap::new();
    for word in peers.iter().flat_map(|peer| &peer.words) {
        let item = word_item(&word.language, &word.word);
        keep_newest(&mut newest, Some(item), word.updated, word);
    }

    let mut changes = Vec::new();
    for (item, (time, word)) in newest {
        if time <= latest(all.get(&item), |_| true) {
            continue;
        }
        let mut rest = word.fields.clone();
        let mut set = Map::new();
        for name in WORD_FIELDS.into_iter().chain(["removed"]) {
            let value = rest.remove(name).filter(|it| *it != false);
            set.insert(name.into(), value.into());
        }
        set.insert("word".into(), word.word.as_str().into());
        set.insert("book".into(), book_of(same, word.work).into());
        set.insert("folder".into(), some_fields(rest));
        changes.push(change(&item, set.into(), Some(time)));
    }
    changes
}

fn word_item(language: &str, word: &str) -> String {
    let word: String = word.nfc().filter(|it| *it != '\u{ad}').collect();
    let mut word = word.replace('’', "'");
    let base = language.split(['-', '_']).next().unwrap_or_default();
    if ["tr", "az"].contains(&base.to_lowercase().as_str()) {
        word = word.replace('I', "ı").replace('İ', "i");
    }
    format!("word:{language}:{}", word.to_lowercase())
}

/// Position, highlights and bookmarks of a book have one time in Android, `edited`.
fn reading_changes(all: &Items, same: &Same, peers: &[Backup]) -> Vec<Change> {
    let mut newest = HashMap::new();
    for peer in peers {
        for (work, time) in &peer.edited {
            keep_newest(&mut newest, book_of(same, *work), *time, (peer, work));
        }
    }
    let mut marks = HashMap::<_, Vec<_>>::new();
    for (item, fields) in all {
        if let Some(book) = value(Some(fields), "book").as_str() {
            let marks = marks.entry(follow(same, book)).or_default();
            marks.push((item.as_str(), fields));
        }
    }

    let mut changes = Vec::new();
    for (book, (time, (peer, work))) in newest {
        let progress = peer.progress.get(work);
        if let Some(position) = progress.and_then(Progress::position) {
            changes.push(change(&book, json!({ "position": position }), Some(time)));
        }
        let pages = progress.filter(|it| it.is_paged()).map(|it| it.pages);
        let old = marks.get(book.as_str()).map_or(&[][..], Vec::as_slice);
        for (mark, new) in [(HIGHLIGHT, &peer.highlights), (BOOKMARK, &peer.bookmarks)] {
            let new = new.get(work).map_or(&[][..], Vec::as_slice);
            changes.extend(mark.changes(&book, time, pages, old, new));
        }
    }
    changes
}

impl Progress {
    fn is_paged(&self) -> bool {
        let extension = self.file.rsplit('.').next().unwrap_or_default();
        let is_paged = ["pdf", "cbz", "cbr", "cb7", "cbt"].contains(&extension);
        is_paged && !self.as_text && self.pages > 0
    }

    fn position(&self) -> Option<Value> {
        if self.is_paged() {
            return Some(json!({ "page": self.page, "pages": self.pages }));
        }
        let page = (self.pages > 0).then_some(self.page as f64 / self.pages as f64);
        let part = self.read.or(page)?.clamp(0.0, 1.0);
        Some(json!({ "offset": 0, "quote": "", "part": part }))
    }
}

impl Mark {
    fn changes(
        &self,
        book: &str,
        time: i64,
        pages: Option<i64>,
        old: &[(&str, &Timed)],
        new: &[Fields],
    ) -> Vec<Change> {
        let of_kind = |item: &str| item.split(':').next() == Some(self.kind);
        let old: Vec<_> = old.iter().filter(|(item, _)| of_kind(item)).collect();
        let mut kept = HashSet::new();
        let mut changes = Vec::new();
        for mark in new {
            let id = self.item(book, mark);
            let known = old
                .iter()
                .find(|(item, fields)| *item == id || self.is_same(fields, mark));
            let item = known.map_or(id, |(item, _)| item.to_string());
            kept.insert(item.clone());
            let known = known.map(|(_, fields)| *fields);
            let is_removed_here =
                value(known, "removed") == true && !value(known, "folder").is_null();
            if !is_removed_here {
                changes.push(change(&item, self.set(book, pages, mark), Some(time)));
            }
        }

        // Marks made here are not in the folder, so they are not missing there.
        let is_missing = |(item, fields): &&&(&str, &Timed)| {
            let fields = Some(*fields);
            !kept.contains(*item)
                && !value(fields, "folder").is_null()
                && value(fields, "removed") != true
        };
        let missing = old.iter().filter(is_missing);
        changes.extend(missing.map(|(item, _)| {
            change(item, json!({ "removed": true, "folder": null }), Some(time))
        }));
        changes
    }

    fn set(&self, book: &str, pages: Option<i64>, mark: &Fields) -> Value {
        let mut rest = mark.clone();
        let mut set = Map::new();
        for name in self.fields {
            set.insert(name.to_string(), rest.remove(*name).into());
        }
        let text = mark.get(self.text).and_then(Value::as_str);
        let position = match pages {
            Some(pages) => {
                let page = mark.get("page").or(mark.get("section"));
                json!({ "page": page.unwrap_or(&0.into()), "pages": pages })
            }
            None => {
                json!({ "offset": 0, "quote": quote(text.unwrap_or("")), "part": 0.0 })
            }
        };
        set.insert(self.position.into(), position);
        set.insert("book".into(), book.into());
        set.insert("folder".into(), rest.into());
        set.insert("removed".into(), Value::Null);
        set.into()
    }

    fn item(&self, book: &str, mark: &Fields) -> String {
        let is_zero = |name| mark.get(name).and_then(Value::as_i64).unwrap_or(0) == 0;
        // Bookmarks in PDFs and comics have only a page.
        let is_page =
            self.kind == BOOKMARK.kind && is_zero("section") && is_zero("offset");

        let mut id = book.to_owned();
        for name in self.id {
            id.push('\n');
            let field = match *name {
                "section" if is_page => "page",
                name => name,
            };
            match mark.get(field) {
                Some(Value::String(text)) => id += text,
                Some(value) => id += &value.to_string(),
                None if *name == "text" => {}
                None => id.push('0'),
            }
        }
        format!("{}:{}", self.kind, &sha256(id.as_bytes())[..32])
    }

    /// Whether this is the same mark under another id, because the book was merged or
    /// the mark came directly from the other device.
    fn is_same(&self, fields: &Timed, mark: &Fields) -> bool {
        let is_equal = |name: &&str| {
            value(Some(fields), name) == mark.get(*name).unwrap_or(&Value::Null)
        };
        if self.kind == HIGHLIGHT.kind {
            return ["text", "created"].iter().all(is_equal);
        }
        let folder = value(Some(fields), "folder");
        let has_same_place = ["section", "offset", "page"]
            .iter()
            .all(|name| folder.get(name) == mark.get(*name));
        is_equal(&"excerpt") && has_same_place
    }
}

/// The start of a text as positions quote it.
fn quote(text: &str) -> String {
    let is_invisible =
        |it: &char| it.is_whitespace() || "\u{ad}\u{200b}\u{2060}\u{feff}".contains(*it);
    text.chars()
        .filter(|it| !is_invisible(it))
        .take(32)
        .collect()
}

/// Android has one total for each day, which already has the pages of all devices.
fn day_changes(all: &Items, peers: &[Backup]) -> Vec<Change> {
    let mut changes = Vec::new();
    for (day, total) in peers.iter().flat_map(|peer| &peer.activity) {
        if day.len() != 10 || day.parse::<Date>().is_err() {
            continue;
        }
        let before = format!("day:{day}:before");
        let days = all.range(format!("day:{day}:")..format!("day:{day};"));
        let counted: i64 = days
            .filter(|(item, _)| **item != before)
            .filter_map(|(_, fields)| value(Some(fields), "pages").as_i64())
            .sum();
        let pages = (*total).min(i32::MAX.into()) - counted;
        if pages > value(all.get(&before), "pages").as_i64().unwrap_or(0) {
            changes.push(change(&before, json!({ "pages": pages }), None));
        }
    }
    changes
}

fn backup(all: &Items) -> Value {
    let mut entries = Vec::new();
    let mut words = Vec::new();
    let mut activity = BTreeMap::<_, i64>::new();
    let mut dismissed = Vec::new();
    let [mut removed, mut covers, mut linked] = [(); 3].map(|()| Map::new());

    for (item, fields) in all {
        let get = |name| value(Some(fields), name);
        let mut parts = item.splitn(3, ':');
        if let (Some("day"), Some(day)) = (parts.next(), parts.next()) {
            let total = activity.entry(day).or_default();
            *total += get("pages").as_i64().unwrap_or(0);
        }
        if item.starts_with("word:") {
            words.extend(word(item, fields));
        }
        let Some(work) = work_of(item) else {
            continue;
        };

        if get("dismissed") == true {
            dismissed.push(work);
        }
        // A picture is shared by the phone that has it.
        if fields.contains_key("coverUrl") && get("cover").is_null() {
            let time = latest(Some(fields), |name| name.starts_with("cover"));
            let image = get("coverUrl").as_str().unwrap_or_default();
            covers.insert(work.to_string(), json!({ "image": image, "time": time }));
        }

        let into = get("same").as_str().and_then(work_of);
        if let Some(into) = into {
            linked.insert(work.to_string(), into.into());
            removed.insert(work.to_string(), fields["same"].0.into());
        } else if get("removed") == true {
            removed.insert(work.to_string(), fields["removed"].0.into());
        } else if get("title").is_string() {
            entries.push(entry(work, fields));
        }
    }

    let activity = activity.into_iter();
    let activity: BTreeMap<_, _> = activity
        .map(|(day, pages)| (day, pages.clamp(0, i32::MAX.into())))
        .collect();
    json!({
        "entries": entries,
        "words": words,
        "activity": activity,
        "dismissed": dismissed,
        "removed": removed,
        "covers": covers,
        "linked": linked,
    })
}

fn entry(work: i32, fields: &Timed) -> Value {
    let get = |name| value(Some(fields), name);
    let mut entry = get("folder").as_object().cloned().unwrap_or_default();
    // The folder is not encrypted. Names leave only if they came from there.
    entry.retain(|name, old| {
        !LENT.contains(&name.as_str()) || value(Some(fields), name) == old
    });

    for name in TEXTS {
        if get(name).is_string() {
            entry.insert(name.into(), get(name).clone());
        }
    }
    for (name, limit) in NUMBERS {
        if let Some(number) = get(name).as_i64() {
            entry.insert(name.into(), number.clamp(0, limit).into());
        }
    }

    let set = fields.iter().filter(|(_, (_, value))| !value.is_null());
    let with = |prefix| {
        let fields = set.clone();
        fields.filter_map(move |(name, (_, value))| {
            Some((name.strip_prefix(prefix)?, value))
        })
    };
    let lists: Vec<_> = with("list:")
        .filter_map(|(_, name)| name.as_str())
        .collect();
    let formats = with("format:").map(|(format, _)| format);
    let formats: Vec<_> = formats.filter(|it| FORMATS.contains(it)).collect();
    let reads = with("read:").filter_map(|(finished, started)| {
        let finished: i64 = finished.parse().ok()?;
        let started = started.as_i64().unwrap_or(0);
        Some(json!({ "started": started, "finished": finished }))
    });
    let shelf = get("shelf").as_str().filter(|it| SHELVES.contains(it));

    entry.insert("lists".into(), lists.into());
    entry.insert("formats".into(), formats.into());
    entry.insert("pastReads".into(), reads.collect());
    entry.insert("work".into(), work.into());
    entry.insert("shelf".into(), shelf.unwrap_or("Want").into());
    let updated = latest(Some(fields), is_in_entry);
    entry.insert("updated".into(), updated.into());
    entry.into()
}

fn word(item: &str, fields: &Timed) -> Option<Value> {
    let get = |name| value(Some(fields), name);
    let language = item.split(':').nth(1)?;
    get("word").as_str()?;
    let mut word = get("folder").as_object().cloned().unwrap_or_default();
    for name in WORD_FIELDS.into_iter().chain(["removed"]) {
        if !get(name).is_null() {
            word.insert(name.into(), get(name).clone());
        }
    }
    word.insert("language".into(), language.into());
    let work = get("book").as_str().and_then(work_of);
    word.insert("work".into(), work.unwrap_or(0).into());
    word.insert("updated".into(), latest(Some(fields), |_| true).into());
    Some(word.into())
}
