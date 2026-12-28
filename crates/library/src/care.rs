// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

//! Books that need care: those that are there twice, lent ones, and what others lack.

use crate::{
    Book, Entry, Fields, Find, Kind, Library, Shelf, author_of, change, files::text,
    follow, is_unknown, plain,
};
use anyhow::Result;
use rusqlite::params;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    hash::{DefaultHasher, Hash, Hasher},
    iter, slice,
};

/// The values of `Kind::Care`, the most urgent first. `Shelf::care` also has `removed`.
const CARE: [&str; 7] = [
    "lent", "twice", "unknown", "author", "cover", "file", "series",
];
/// Most books have neither, so nothing is wrong with them.
const USUAL: [&str; 2] = ["file", "series"];

/// Fields that only make sense together. The text says whether they are there.
const TOGETHER: [[&str; 2]; 4] = [
    ["file", "fileType"],
    ["cover", "coverUrl"],
    ["series", "volume"],
    ["lentTo", "lentOn"],
];
/// What changes when another file of a book is read.
const OF_FILE: [&str; 3] = ["file", "fileType", "position"];
const DAY: u64 = 24 * 60 * 60 * 1000;

impl Book {
    pub(crate) fn care(&self) -> impl Iterator<Item = &'static str> {
        let needs = [
            !self.lent_to.is_empty(),
            self.twin > 0,
            self.item.starts_with("book:"),
            self.author.is_empty(),
            !self.has_cover,
            !self.has_file,
            self.series.is_empty(),
        ];
        let needs = CARE.into_iter().zip(needs);
        needs.filter_map(|(name, is_needed)| is_needed.then_some(name))
    }
}

impl Shelf {
    /// Why books need care, with the number of books. No series is no reason.
    pub fn care(&self) -> Vec<Entry> {
        let all: Vec<_> = (0..self.books.len()).collect();
        let mut values = self.values(Kind::Care, &all);
        values.retain(|it| it.value != "series");
        values.extend((self.removed > 0).then(|| Entry {
            kind: Kind::Care,
            value: "removed".into(),
            label: "removed".into(),
            count: self.removed,
            read: 0,
            id: None,
        }));
        values
    }

    pub fn needs_care(&self) -> bool {
        let is_unusual = |it| !USUAL.contains(&it);
        self.removed > 0 || self.books.iter().any(|book| book.care().any(is_unusual))
    }
}

/// Where a value of `Kind::Care` is among the others.
pub(crate) fn urgency(value: &str) -> usize {
    CARE.iter()
        .position(|it| *it == value)
        .unwrap_or(CARE.len())
}

/// Gives books that are probably the same one the same `twin`. `numbers` has the hash of
/// the file and the ISBN of each book, or empty texts.
pub(crate) fn find_twins(books: &mut [Book], numbers: &[[String; 2]]) {
    let same = |kind: usize| grouped(numbers.iter().map(|it| it[kind].as_str()));
    let mut alike = [same(0), same(1)].concat();
    let titles = grouped(books.iter().map(|book| title_key(&book.title)));
    for group in titles {
        let author = |book: usize| author_key(&books[book].author);
        let volume = |book: usize| match books[book].volume {
            0 => String::new(),
            volume => volume.to_string(),
        };
        let language = |book: usize| books[book].spoken().to_lowercase();
        let groups = apart(group, author).into_iter();
        let groups = groups.flat_map(|it| apart(it, volume));
        alike.extend(groups.flat_map(|it| apart(it, language)));
    }

    // The first book of those that belong together, also across two groups.
    let mut firsts: Vec<_> = (0..books.len()).collect();
    for group in alike {
        for &book in &group[1..] {
            let [one, other] = [first(&firsts, group[0]), first(&firsts, book)];
            firsts[one.max(other)] = one.min(other);
        }
    }
    for book in 0..books.len() {
        let first = first(&firsts, book);
        if first != book {
            books[first].twin = first + 1;
            books[book].twin = first + 1;
        }
    }
}

fn first(firsts: &[usize], mut book: usize) -> usize {
    while firsts[book] != book {
        book = firsts[book];
    }
    book
}

/// The books with the same key, if there are several. Sorting hashes is much faster than
/// a map of texts.
fn grouped(keys: impl Iterator<Item = impl AsRef<str>>) -> Vec<Vec<usize>> {
    let mut hashes = Vec::new();
    for (book, key) in keys.enumerate() {
        if !key.as_ref().is_empty() {
            let mut hasher = DefaultHasher::new();
            key.as_ref().hash(&mut hasher);
            hashes.push((hasher.finish(), book));
        }
    }
    hashes.sort_unstable();
    let groups = hashes.chunk_by(|one, other| one.0 == other.0);
    let groups = groups.filter(|group| group.len() > 1);
    groups
        .map(|group| group.iter().map(|it| it.1).collect())
        .collect()
}

/// Splits books that are known to differ, such as the volumes of a comic. Those of which
/// it is not known are left out then, because they could be any of them.
fn apart(group: Vec<usize>, key: impl Fn(usize) -> String) -> Vec<Vec<usize>> {
    let mut known = BTreeMap::<_, Vec<_>>::new();
    for &book in &group {
        known.entry(key(book)).or_default().push(book);
    }
    known.remove("");
    match known.len() {
        0 | 1 => vec![group],
        _ => known.into_values().collect(),
    }
}

/// Without what Goodreads adds in brackets, such as the series.
fn title_key(title: &str) -> String {
    let title = title.split(" (").next().unwrap_or_default();
    let mut key = plain(title);
    key.retain(char::is_alphanumeric);
    key
}

/// The same for `Ende, Michael` and `Michael Ende`.
fn author_key(author: &str) -> String {
    let author = plain(author);
    let names = author.split(|it: char| !it.is_alphanumeric());
    let mut names: Vec<_> = names.filter(|it| !it.is_empty()).collect();
    names.sort_unstable();
    names.join(" ")
}

impl Library {
    /// Makes books one, as one step for `undo`. `into` keeps what it has and gets what
    /// only the others know.
    pub fn merge(&mut self, books: &[String], into: &str) -> Result<()> {
        self.in_one_step(|library| {
            for book in books {
                let same = library.same()?;
                if follow(&same, into) == follow(&same, book) {
                    continue;
                }
                let known = library.store.item(into)?;
                let set = joined(&known, &library.store.item(book)?);
                let link = Fields::from_iter([("same".into(), into.into())]);
                library.change(vec![
                    change(book, link.into(), None),
                    change(into, set.into(), None),
                ])?;
            }
            Ok(())
        })
    }

    /// The book that this one became a part of, or itself.
    pub fn current(&self, book: &str) -> Result<String> {
        Ok(follow(&self.same()?, book).into())
    }

    /// Looks for books in the catalogue again, for example after their title was
    /// corrected, as one step for `undo`. Returns how many were found.
    pub fn recognise(&mut self, books: &[String], find: Find) -> Result<usize> {
        self.in_one_step(|library| {
            let mut count = 0;
            for book in books.iter().filter(|it| it.starts_with("book:")) {
                let fields = library.store.item(book)?;
                let get = |name| text(&fields, name).unwrap_or_default();
                let Some(found) = find(get("isbn"), get("title"), get("author")) else {
                    continue;
                };
                let into = library.current(&format!("work:{}", found.id))?;
                if is_unknown(&library.store.item(&into)?) {
                    let set = json!({
                        "title": found.title, "author": author_of(&found),
                        "removed": null, "dismissed": null,
                    });
                    library.change(vec![change(&into, set, None)])?;
                }
                library.merge(slice::from_ref(book), &into)?;
                count += 1;
            }
            Ok(count)
        })
    }

    /// The books that became part of this one but have another file, with its type.
    pub fn other_files(&self, book: &str) -> Result<Vec<(String, String)>> {
        let same = self.same()?;
        let own = self.store.item(book)?;
        let mut files = Vec::new();
        for item in same.keys() {
            if item == book || follow(&same, item) != book {
                continue;
            }
            let other = self.store.item(item)?;
            if other.contains_key("file") && other.get("file") != own.get("file") {
                let kind = text(&other, "fileType").unwrap_or_default();
                files.push((item.clone(), kind.into()));
            }
        }
        files.sort();
        Ok(files)
    }

    /// Reads the file of `other`, see `other_files`, instead of the one of `book`, which
    /// takes its place.
    pub fn swap_files(&mut self, book: &str, other: &str) -> Result<()> {
        let of_file = |item: &str| -> Result<Fields> {
            let mut fields = self.store.item(item)?;
            let field = |name: &str| (name.into(), fields.remove(name).into());
            Ok(OF_FILE.map(field).into_iter().collect())
        };
        let (new, old) = (of_file(other)?, of_file(book)?);
        self.change(vec![
            change(book, new.into(), None),
            change(other, old.into(), None),
        ])
    }

    /// Remembers whether a picture was found for a book, which only shows when it is
    /// looked for.
    pub fn note_cover(&self, book: &str, is_there: bool) -> Result<()> {
        let change = match is_there {
            true => "DELETE FROM uncovered WHERE item = ?",
            false => "INSERT OR IGNORE INTO uncovered VALUES (?)",
        };
        self.files.execute(change, params![book])?;
        Ok(())
    }

    pub(crate) fn uncovered(&self) -> Result<HashSet<String>> {
        let mut books = self.files.prepare("SELECT item FROM uncovered")?;
        let books = books.query_map([], |row| row.get(0))?;
        Ok(books.collect::<Result<_, _>>()?)
    }
}

/// Whether `known` keeps its own file, so that the position in the one of `other` means
/// nothing there.
pub(crate) fn has_other_file(known: &Fields, other: &Fields) -> bool {
    known.contains_key("file") && known.get("file") != other.get("file")
}

/// What `known` gets if `other` becomes a part of it.
fn joined(known: &Fields, other: &Fields) -> Fields {
    let has_text =
        |book: &Fields, names: &[&str]| names.iter().any(|it| text(book, it).is_some());
    let is_complete = |name: &str| {
        let mut groups = TOGETHER.iter().filter(|names| names.contains(&name));
        groups.any(|names| has_text(known, names))
    };
    let mut set = other.clone();
    set.retain(|name, _| {
        let is_own = ["same", "removed", "dismissed"].contains(&name.as_str());
        !is_own && !known.contains_key(name) && !is_complete(name)
    });
    for names in TOGETHER {
        if has_text(other, &names) && !has_text(known, &names) {
            let value = |name: &str| other.get(name).cloned().into();
            set.extend(names.map(|name| (name.into(), value(name))));
        }
    }

    for name in ["notes", "review"] {
        let (Some(one), Some(two)) = (text(known, name), text(other, name)) else {
            continue;
        };
        let both = match (one.contains(two), two.contains(one)) {
            (true, _) => one.into(),
            (_, true) => two.into(),
            _ => format!("{one}\n\n{two}"),
        };
        set.insert(name.into(), both.into());
    }
    // Another person can have the other copy.
    if let (Some(one), Some(two)) = (text(known, "lentTo"), text(other, "lentTo")) {
        let new = two
            .split(", ")
            .filter(|name| one.split(", ").all(|it| it != *name));
        let names: Vec<_> = iter::once(one).chain(new).collect();
        set.insert("lentTo".into(), names.join(", ").into());
        let days = [known, other].map(|it| it.get("lentOn").and_then(Value::as_i64));
        set.insert("lentOn".into(), days.into_iter().flatten().min().into());
    }

    match text(known, "file") {
        Some(_) if has_other_file(known, other) => _ = set.remove("position"),
        None if text(other, "file").is_some() => {
            let position = other.get("position").or(known.get("position"));
            set.insert("position".into(), position.cloned().into());
        }
        _ => {}
    }
    let time = |book: &Fields, name| book.get(name).and_then(Value::as_i64);
    if let (Some(one), Some(two)) = (time(known, "added"), time(other, "added")) {
        set.insert("added".into(), one.min(two).into());
    }

    set.extend(joined_reading(known, other));
    set
}

/// The book that was begun says how it stands. If both were read at different times, the
/// other time becomes an earlier one.
fn joined_reading(known: &Fields, other: &Fields) -> Fields {
    let is_begun =
        |book| text(book, "shelf").is_some_and(|it| !["Want", ""].contains(&it));
    let (main, rest) = match is_begun(other) && !is_begun(known) {
        true => (other, known),
        false => (known, other),
    };
    let time = |book: &Fields, name| book.get(name).and_then(Value::as_i64);
    let is_same = |day: i64| match time(main, "finished") {
        Some(finished) => finished.abs_diff(day) < DAY,
        None => text(main, "shelf") == Some("Read"),
    };
    let mut set = Fields::new();
    let earlier = time(rest, "finished").filter(|day| !is_same(*day));
    if let Some(day) = earlier {
        let started = time(rest, "started").unwrap_or(0);
        set.insert(format!("read:{day}"), started.into());
    }
    for name in ["shelf", "page", "started", "finished"] {
        let is_taken = earlier.is_some() && ["started", "finished"].contains(&name);
        let value = main.get(name).or(rest.get(name).filter(|_| !is_taken));
        set.insert(name.into(), value.cloned().into());
    }
    set
}
