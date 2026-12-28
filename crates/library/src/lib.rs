// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

//! The books of the app. Every function can take long, so call them on another thread
//! than the one of the window.

mod about;
mod backup;
mod care;
mod catalogue;
mod check;
mod files;
mod folder;
mod import;
mod notes;
mod offline;
mod recommend;
mod shelf;
mod statistics;
mod views;
mod watch;

pub use about::{About, Tag, tag};
pub use backup::Backup;
pub use catalogue::{Catalogue, Found, Wanted, author_of};
pub use check::FileState;
pub use files::{Cover, Find, NoCover, find_books, replace_file};
pub use notes::{Note, NoteKind, markdown};
pub use recommend::{Own, Reason, Suggestion};
pub use shelf::{
    Book, Kind, LENGTHS, Order, Reading, Shelf, Sort, Value as Entry, matches, plain,
};
pub use statistics::{Day, Goal, Goals, PAGES_A_DAY, Part, Statistics};
pub use sync::{Change, Store, device_id};
pub use views::View;
pub use watch::{Looked, SETTLED, Watch};

use anyhow::Result;
use files::isbn13;
use jiff::{Timestamp, ZonedDateTime, tz::TimeZone};
use rusqlite::Connection;
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    iter::Peekable,
    path::{Path, PathBuf},
    sync::Arc,
    thread,
    vec::IntoIter,
};
use sync::Have;

type Fields = Map<String, Value>;

/// The fields of an item with the time each was changed.
type Timed = BTreeMap<String, (i64, Value)>;

/// A field of all items in the order of their ids.
type Sorted<T = Value> = Peekable<IntoIter<(String, T)>>;

pub struct Library {
    /// For reading. Changes by the user go through `change`, so they can be undone.
    pub store: Store,
    path: PathBuf,
    device: String,
    books: PathBuf,
    covers: PathBuf,
    /// Where the files are. Not in the store, because that is the same on all devices.
    files: Connection,
    undo: Vec<Vec<Change>>,
}

impl Library {
    /// Opens the library in the file `path`, whose books are in the folder `books`.
    pub fn open(path: &Path, books: &Path, device: &str) -> Result<Library> {
        fs::create_dir_all(books)?;
        Ok(Library {
            store: Store::open(path, device)?,
            path: path.into(),
            device: device.into(),
            books: books.canonicalize()?,
            covers: path.with_extension("covers"),
            files: files::open_index(&path.with_extension("files"))?,
            undo: Vec::new(),
        })
    }

    /// The same on all devices that have this library.
    pub fn id(&self) -> &str {
        let name = self.path.file_stem().unwrap_or_default();
        name.to_str().unwrap_or_default()
    }

    /// Where the pictures are that were chosen as covers, named by their SHA-256.
    pub fn picture_folder(&self) -> &Path {
        &self.covers
    }

    pub fn shelf(&self, sort: impl Into<Sort>) -> Result<Shelf> {
        self.read_shelf(sort.into(), false)
    }

    /// The books that were removed and can be brought back.
    pub fn removed_books(&self, sort: impl Into<Sort>) -> Result<Shelf> {
        self.read_shelf(sort.into(), true)
    }

    fn read_shelf(&self, sort: Sort, is_removed: bool) -> Result<Shelf> {
        let removed = self.removed()?;
        let uncovered = self.uncovered()?;
        let same = self.same()?;
        let fields = [
            "title", "author", "shelf", "added", "language", "rating", "series",
            "volume", "year", "pages", "file", "finished", "started", "isbn", "cover",
            "coverUrl", "lentTo", "lentOn",
        ];
        let (path, device) = (&self.path, &self.device);
        let read = |field| sorted(&Store::open(path, device)?, field);
        let (found, abouts) = thread::scope(|scope| {
            let threads = fields.map(|field| scope.spawn(move || read(field)));
            let abouts = self.abouts();
            let found = threads.map(|it| it.join().expect("reading does not panic"));
            (found, abouts)
        });
        let mut values = found.into_iter().collect::<Result<Vec<_>>>()?;
        let (titles, others) = values.split_first_mut().expect("there are eighteen");
        let [
            authors,
            shelves,
            added,
            languages,
            ratings,
            series,
            volumes,
            years,
            pages,
            files,
            finished,
            started,
            isbns,
            covers,
            addresses,
            borrowers,
            lent,
        ] = others
        else {
            unreachable!("there are eighteen")
        };
        let (mut abouts, tags) = (abouts?.into_iter().peekable(), self.tags()?);
        // Many books share few tags.
        let mut slugs = HashSet::<Arc<str>>::new();
        let mut shared = |slug: &str| match slugs.get(slug) {
            Some(known) => known.clone(),
            None => {
                slugs.insert(slug.into());
                slugs.get(slug).expect("just inserted").clone()
            }
        };
        let mut own_tags = HashMap::<_, Vec<_>>::new();
        for (item, field, label) in self.store.fields("tag:")? {
            own_tags.entry(item).or_default().push((field, label));
        }
        let mut lists = HashMap::<_, Vec<_>>::new();
        for (item, field, _) in self.store.fields("list:")? {
            lists.entry(item).or_default().push(field);
        }

        let mut earlier = HashMap::<_, Vec<_>>::new();
        for (item, field, started) in self.store.fields("read:")? {
            let Ok(finished) = field["read:".len()..].parse::<i64>() else {
                continue;
            };
            let started = started.as_i64().unwrap_or(0);
            earlier.entry(item).or_default().push((started, finished));
        }
        let zone = TimeZone::system();
        let today = ZonedDateTime::now().date();
        let day = |time: i64| {
            let time = Timestamp::from_millisecond(time)
                .ok()
                .filter(|_| time > 0)?;
            Some(zone.to_datetime(time).date())
        };
        let reading = |(started, finished): (i64, i64)| {
            let ended = day(finished).unwrap_or(today);
            Some(Reading {
                started: day(started).or(day(finished))?.min(ended),
                ended,
                is_finished: finished > 0,
            })
        };

        let mut books = Vec::new();
        let mut numbers = Vec::new();
        let mut others = 0;
        for (item, title) in titles {
            let is_merged = same.contains_key(&item) && follow(&same, &item) != item;
            if !is_book(&item) || is_merged {
                continue;
            }
            if removed.contains(&item) != is_removed {
                others += 1;
                continue;
            }
            let about = take(&mut abouts, &item);
            // What the user wrote counts more than the catalogue.
            let volume = take(volumes, &item).as_i64();
            let (series, volume) = match take(series, &item) {
                Value::String(name) => (name, volume.unwrap_or(0)),
                _ => (about.series, volume.unwrap_or(about.volume)),
            };
            let published = take(years, &item).as_i64().unwrap_or(about.year);
            let pages = take(pages, &item).as_i64().unwrap_or(about.pages);
            let mut tags: Vec<_> = about.tags.iter().map(|it| shared(it)).collect();
            for (field, label) in own_tags.remove(&item).into_iter().flatten() {
                let slug = &field["tag:".len()..];
                tags.retain(|tag| **tag != *slug);
                if label != "" {
                    tags.push(shared(slug));
                }
            }
            let finished = take(finished, &item).as_i64().unwrap_or(0);
            let shelf = into_text(take(shelves, &item));
            let started = take(started, &item).as_i64().unwrap_or(0);
            let has_last = shelf == "Reading" || finished > 0;
            let last = has_last.then_some((started, finished));
            let earlier = earlier.remove(&item).into_iter().flatten().chain(last);
            let mut readings: Vec<_> = earlier.filter_map(reading).collect();
            readings.sort_unstable();
            let file = into_text(take(files, &item));
            let has_file = !file.is_empty();
            let isbn = into_text(take(isbns, &item));
            numbers.push([file, isbn13(&isbn).unwrap_or_default()]);
            let is_chosen =
                !take(covers, &item).is_null() | !take(addresses, &item).is_null();
            // Else it is one until it was looked for.
            let can_have_cover = has_file || item.starts_with("work:");
            books.push(Book {
                title: into_text(title),
                author: into_text(take(authors, &item)),
                shelf,
                added: take(added, &item).as_i64().unwrap_or(0),
                lists: lists.remove(&item).unwrap_or_default(),
                language: into_text(take(languages, &item)),
                rating: take(ratings, &item).as_i64().unwrap_or(0),
                has_file,
                has_cover: is_chosen || can_have_cover && !uncovered.contains(&item),
                lent_to: into_text(take(borrowers, &item)),
                lent_on: take(lent, &item).as_i64().unwrap_or(0),
                twin: 0,
                series,
                volume,
                tags,
                finished,
                readings,
                year: published,
                pages,
                description: about.description,
                item,
            });
        }
        if !is_removed {
            care::find_twins(&mut books, &numbers);
        }
        let mut shelf = Shelf::new(books, sort, tags);
        shelf.removed = if is_removed { 0 } else { others };
        Ok(shelf)
    }

    /// Records what the user changed, as one step for `undo`.
    pub fn change(&mut self, changes: Vec<Change>) -> Result<()> {
        let before = changes.iter().map(|change| self.before(change));
        let before = before.collect::<Result<Vec<_>>>()?;
        let is_new = |(old, new): (&Change, &Change)| {
            let is_same = |(name, value)| old.set.get(name) == Some(value);
            !new.set.iter().all(is_same)
        };
        let has_changed = before.iter().zip(&changes).any(is_new);
        self.store.set(changes)?;
        if has_changed {
            self.undo.push(before);
        }
        Ok(())
    }

    /// Makes all that `other`, the same library opened a second time, changed one step
    /// for `undo` here. So a long import does not block this one.
    pub fn take_steps(&mut self, other: Library) {
        let step: Vec<_> = other.undo.into_iter().flatten().collect();
        if !step.is_empty() {
            self.undo.push(step);
        }
    }

    /// Adds all books of another library, with the age of every field. A book that only
    /// one of the two has removed stays. Not a step for `undo`.
    pub fn take_over(&self, other: &Library) -> Result<()> {
        let (removed, same) = (other.removed()?, other.same()?);
        let is_gone = |item: &str| {
            [item, follow(&same, item)]
                .iter()
                .any(|it| removed.contains(*it))
        };
        let mut changes = Vec::new();
        for (item, all) in other.everything()? {
            if is_gone(&item) {
                continue;
            }
            let mut by_time = BTreeMap::<i64, Fields>::new();
            for (name, (time, value)) in all {
                if !value.is_null() {
                    by_time.entry(time).or_default().insert(name, value);
                }
            }
            for (time, set) in by_time {
                changes.push(change(&item, set.into(), Some(time)));
            }
            // Devices of this library may have removed it, which is not known here yet.
            // Null alone would change nothing, so it would not be recorded.
            if is_book(&item) || item.starts_with("word:") {
                for removed in [json!(true), Value::Null] {
                    changes.push(change(&item, json!({ "removed": removed }), None));
                }
            }
        }
        self.take_files(other)?;
        self.store.set(changes)
    }

    /// Takes back the last step of this session. Returns false if there is none.
    pub fn undo(&mut self) -> Result<bool> {
        let Some(mut step) = self.undo.pop() else {
            return Ok(false);
        };
        step.reverse();
        self.store.set(step)?;
        Ok(true)
    }

    fn before(&self, change: &Change) -> Result<Change> {
        let known = self.store.item(&change.item)?;
        let old = |name: &String| known.get(name).cloned().unwrap_or_default();
        let set = if known.is_empty() {
            // It may only have become known because it was not wanted.
            fields(json!({ "removed": true, "dismissed": null }))
        } else {
            let names = change.set.keys();
            names.map(|name| (name.clone(), old(name))).collect()
        };
        Ok(Change {
            item: change.item.clone(),
            set,
            time: None,
        })
    }

    /// Records where a book is open. Not a step for `undo`.
    pub fn read_to(&self, book: &str, position: Value, pages_turned: u32) -> Result<()> {
        let mut changes = vec![change(book, json!({ "position": position }), None)];
        if pages_turned > 0 {
            let day = format!(
                "day:{}:{}",
                ZonedDateTime::now().date(),
                self.store.device()?
            );
            let read = self.store.item(&day)?;
            let read = read.get("pages").and_then(Value::as_i64).unwrap_or(0);
            let pages = read.saturating_add(pages_turned.into());
            changes.push(change(&day, json!({ "pages": pages }), None));
        }
        self.store.set(changes)
    }

    /// Moves a book the user wanted to read to those being read. Not a step for `undo`.
    pub fn start_reading(&self, book: &str) -> Result<()> {
        let fields = self.store.item(book)?;
        if fields.get("shelf") != Some(&"Want".into()) {
            return Ok(());
        }
        self.store
            .set(vec![change(book, put_on(&fields, "Reading"), None)])
    }

    /// The pages read on each day, such as `2026-12-27`, on all devices.
    pub fn days(&self) -> Result<BTreeMap<String, i64>> {
        let mut days = BTreeMap::new();
        for (item, pages) in self.store.field("pages")? {
            let mut parts = item.split(':');
            if let (Some("day"), Some(day)) = (parts.next(), parts.next()) {
                let total: &mut i64 = days.entry(day.into()).or_default();
                *total = total.saturating_add(pages.as_i64().unwrap_or(0));
            }
        }
        Ok(days)
    }

    /// The highlights or bookmarks of a book. `kind` is `highlight` or `bookmark`.
    pub fn marks(&self, kind: &str, book: &str) -> Result<Vec<(String, Fields)>> {
        let same = self.same()?;
        let mut marks = Vec::new();
        for (item, of) in self.store.field("book")? {
            let is_kind = item.split(':').next() == Some(kind);
            if !is_kind || of.as_str().is_none_or(|of| follow(&same, of) != book) {
                continue;
            }
            let mark = self.store.item(&item)?;
            if mark.get("removed") != Some(&true.into()) {
                marks.push((item, mark));
            }
        }
        Ok(marks)
    }

    /// The names of all lists by their field.
    pub fn lists(&self) -> Result<BTreeMap<String, String>> {
        let lists = self.store.fields("list:")?.into_iter();
        Ok(lists
            .map(|(_, field, name)| (field, into_text(name)))
            .collect())
    }

    /// Gives a list another name, or takes all books off it, as one step for `undo`.
    pub fn rename_list(&mut self, old: &str, name: Option<&str>) -> Result<()> {
        let books = self.store.fields(old)?.into_iter();
        let books = books.filter(|(_, field, _)| field == old);
        let changes = books.map(|(item, ..)| {
            let mut set = Fields::from_iter([(old.into(), Value::Null)]);
            set.extend(name.map(list));
            let time = None;
            Change { item, set, time }
        });
        self.change(changes.collect())
    }

    /// Makes two books one, as another device did. The age of every field stays.
    fn merged(
        &self,
        all: &BTreeMap<String, Timed>,
        book: &str,
        into: &str,
        time: Option<i64>,
    ) -> Result<Vec<Change>> {
        let same = self.same()?;
        if follow(&same, into) == follow(&same, book) {
            return Ok(Vec::new());
        }

        let known = self.store.item(into)?;
        let has_other_file = care::has_other_file(&known, &self.store.item(book)?);
        let mut changes = vec![change(book, json!({ "same": into }), time)];
        for (name, (time, value)) in all.get(book).into_iter().flatten() {
            let is_own = ["same", "removed"].contains(&name.as_str())
                || name == "position" && has_other_file;
            // The type belongs to the file, so it is never taken without it.
            let needed = if name == "fileType" { "file" } else { name };
            if !is_own && !known.contains_key(needed) {
                changes.push(change(into, json!({ name: value }), Some(*time)));
            }
        }
        Ok(changes)
    }

    /// All items, also removed ones, with their cleared fields.
    fn everything(&self) -> Result<BTreeMap<String, Timed>> {
        let mut items = BTreeMap::<_, Timed>::new();
        let mut have = Have::new();
        loop {
            // One answer has only as much as fits into a message.
            let changes = self.store.missing(&have, u32::MAX)?;
            if changes.is_empty() {
                return Ok(items);
            }
            for change in changes {
                let time = change.time.0;
                let fields = change.set.into_iter();
                let fields = fields.map(|(name, value)| (name, (time, value)));
                items.entry(change.item).or_default().extend(fields);
                have.insert(change.device, change.number);
            }
        }
    }

    fn removed(&self) -> Result<HashSet<String>> {
        let removed = self.store.field("removed")?.into_iter();
        let removed = removed.filter(|(_, value)| *value == true);
        Ok(removed.map(|(item, _)| item).collect())
    }

    /// The books that were merged into another one.
    fn same(&self) -> Result<HashMap<String, String>> {
        self.texts("same")
    }

    fn texts(&self, field: &str) -> Result<HashMap<String, String>> {
        let texts = self.store.field(field)?.into_iter();
        let texts = texts.filter_map(|(item, value)| match value {
            Value::String(text) => Some((item, text)),
            _ => None,
        });
        Ok(texts.collect())
    }
}

/// The field and value that put a book on a list. Null instead takes it off.
pub fn list(name: &str) -> (String, Value) {
    let name = name.replace(',', " ");
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    (format!("list:{}", name.to_lowercase()), name.into())
}

/// The id of a new item, such as a `highlight` or `bookmark`.
pub fn new_item(kind: &str) -> Result<String> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes)?;
    Ok(format!("{kind}:{}", hex::encode(bytes)))
}

/// Whether these are the fields of an item that is no book of the user. A mark that it
/// is not wanted does not make it one.
pub fn is_unknown(book: &Fields) -> bool {
    book.contains_key("removed") || !book.contains_key("title")
}

fn is_book(item: &str) -> bool {
    item.starts_with("work:") || item.starts_with("book:")
}

/// The book that `item` was merged into, or itself.
fn follow<'a>(same: &'a HashMap<String, String>, item: &'a str) -> &'a str {
    let mut seen = vec![item];
    while let Some(next) = same.get(seen[seen.len() - 1]) {
        // Two devices can merge the same books in opposite directions.
        if let Some(start) = seen.iter().position(|it| it == next) {
            return seen[start..].iter().min().expect("has the start");
        }
        seen.push(next);
    }
    seen[seen.len() - 1]
}

/// Much faster to go through side by side than maps.
fn sorted(store: &Store, field: &str) -> Result<Sorted> {
    let mut values = store.field(field)?;
    values.sort_unstable_by(|(one, _), (other, _)| one.cmp(other));
    Ok(values.into_iter().peekable())
}

/// The value of an item. Those of the items before it are skipped.
fn take<T: Default>(values: &mut Sorted<T>, item: &str) -> T {
    while values.next_if(|(it, _)| it.as_str() < item).is_some() {}
    let value = values.next_if(|(it, _)| it == item);
    value.map(|(_, value)| value).unwrap_or_default()
}

fn into_text(value: Value) -> String {
    match value {
        Value::String(text) => text,
        _ => String::new(),
    }
}

fn change(item: &str, set: Value, time: Option<i64>) -> Change {
    let (item, set) = (item.into(), fields(set));
    Change { item, set, time }
}

fn fields(value: Value) -> Fields {
    match value {
        Value::Object(fields) => fields,
        _ => Fields::new(),
    }
}

/// Moving a book to another shelf also dates it, and reading it again keeps when it was
/// read before. The app for Android does the same.
pub fn put_on(book: &Fields, shelf: &str) -> Value {
    let now = Timestamp::now().as_millisecond();
    let started = book.get("started").cloned().unwrap_or(json!(0));
    let finished = book.get("finished").and_then(Value::as_i64);
    match (shelf, finished) {
        ("Reading", Some(finished)) => json!({
            "shelf": shelf,
            "started": now,
            "finished": null,
            "page": null,
            format!("read:{finished}"): started,
        }),
        ("Reading", None) => json!({ "shelf": shelf, "started": now }),
        ("Read", _) => json!({ "shelf": shelf, "finished": now }),
        _ => json!({ "shelf": shelf }),
    }
}
