// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use crate::{
    Fields, Find, Library, Order, fields,
    files::{MAX_BOOK, Source, isbn13, read, sha256, text},
    list, tag,
};
use anyhow::{Context, Result, ensure};
use jiff::{Timestamp, civil::Date, tz::TimeZone};
use rusqlite::{Connection, OpenFlags, Row};
use serde_json::{Map, Value, json};
use std::{collections::HashMap, path::Path};

const MAX_CSV: u64 = 64 * 1024 * 1024;
const DATE: &str = "%Y/%m/%d";
const FORMULA_STARTS: [char; 6] = ['=', '+', '-', '@', '\t', '\r'];

/// Which file of a book in Calibre is taken, the best first.
const FORMATS: [&str; 9] = [
    "EPUB", "AZW3", "MOBI", "FB2", "PDF", "CBZ", "DOCX", "TXT", "HTML",
];

/// Shelves as Goodreads and StoryGraph name them. The first name of each is written.
const SHELF_NAMES: [(&str, &str); 6] = [
    ("read", "Read"),
    ("currently-reading", "Reading"),
    ("to-read", "Want"),
    ("did-not-finish", "Abandoned"),
    ("dnf", "Abandoned"),
    ("paused", "Reading"),
];

const COLUMNS: [&str; 10] = [
    "Title",
    "Author",
    "ISBN",
    "My Rating",
    "Date Read",
    "Date Added",
    "Exclusive Shelf",
    "Bookshelves",
    "My Review",
    "Private Notes",
];

const CALIBRE_BOOKS: &str = "
    SELECT title, path, unixepoch(timestamp) * 1000,
        (SELECT json_group_array(name) FROM (
            SELECT name FROM books_authors_link JOIN authors ON authors.id = author
            WHERE book = books.id ORDER BY books_authors_link.id)),
        (SELECT val FROM identifiers WHERE book = books.id AND type = 'isbn'),
        (SELECT ratings.rating FROM books_ratings_link
            JOIN ratings ON ratings.id = books_ratings_link.rating
            WHERE book = books.id),
        (SELECT json_group_array(name) FROM books_tags_link
            JOIN tags ON tags.id = tag WHERE book = books.id),
        (SELECT json_group_object(format, name) FROM data WHERE book = books.id),
        (SELECT name FROM books_series_link JOIN series ON series.id = series
            WHERE book = books.id),
        CAST(series_index AS INTEGER)
    FROM books LIMIT 1000000";

struct CalibreBook {
    fields: Fields,
    added: Option<i64>,
    folder: String,
    /// The names of the files without extension by their format.
    files: HashMap<String, String>,
}

impl Library {
    /// Adds the books of a Calibre folder as one step for `undo` and returns them.
    /// Nothing in that folder changes. Without `copy` the files are used where they are.
    /// `failed` gets the titles of books whose files cannot be read.
    pub fn import_calibre(
        &mut self,
        folder: &Path,
        copy: bool,
        find: Find,
        failed: &mut Vec<String>,
    ) -> Result<Vec<String>> {
        let folder = folder.canonicalize()?;
        let calibre = Connection::open_with_flags(
            folder.join("metadata.db"),
            OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        calibre.execute_batch("PRAGMA trusted_schema = OFF")?;
        let books = calibre
            .prepare(CALIBRE_BOOKS)
            .context("This is not a Calibre library")?
            .query_and_then([], calibre_book)?
            .collect::<Result<Vec<_>>>()?;

        let mut known = self.known()?;
        self.in_one_step(|library| {
            let books = books.into_iter().map(|book| {
                let source = book.source(&folder, copy);
                if source.is_none() && !book.files.is_empty() {
                    failed.extend(text(&book.fields, "title").map(str::to_owned));
                }
                library.put(&mut known, book.fields, source, book.added, find)
            });
            books.collect()
        })
    }

    /// Adds the books of a CSV file by Goodreads, StoryGraph or Shelf as one step for
    /// `undo` and returns them.
    pub fn import_csv(&mut self, path: &Path, find: Find) -> Result<Vec<String>> {
        let content = read(path, MAX_CSV)?;
        let content = String::from_utf8_lossy(&content);
        let mut reader = csv::ReaderBuilder::new()
            .flexible(true)
            .from_reader(content.trim_start_matches('\u{feff}').as_bytes());
        let header = reader.headers()?.iter();
        let header: Vec<_> = header.map(|it| it.trim().to_lowercase()).collect();
        ensure!(
            header.iter().any(|it| it == "title"),
            "The file has no column with titles"
        );

        let mut known = self.known()?;
        self.in_one_step(|library| {
            let mut items = Vec::new();
            for row in reader.records() {
                let row = row?;
                let cells = header.iter().map(String::as_str).zip(row.iter());
                let book = csv_book(&cells.collect());
                if text(&book, "title").is_none_or(str::is_empty) {
                    continue;
                }
                let added = book.get("added").and_then(Value::as_i64);
                let finished = book.get("finished").and_then(Value::as_i64);
                let time = added.max(finished);
                items.push(library.put(&mut known, book, None, time, find)?);
            }
            Ok(items)
        })
    }

    /// All books in the columns of Goodreads, which other programs can read too.
    pub fn export_csv(&self) -> Result<String> {
        let mut writer = csv::Writer::from_writer(Vec::new());
        writer.write_record(COLUMNS)?;
        for book in self.shelf(Order::Added)?.books {
            let fields = self.store.item(&book.item)?;
            let get = |name| text(&fields, name).unwrap_or_default().to_owned();
            let date = |name| fields.get(name).and_then(date_text).unwrap_or_default();
            let rating = fields.get("rating").and_then(Value::as_i64).unwrap_or(0);
            let shelf = SHELF_NAMES.iter().find(|(_, shelf)| *shelf == book.shelf);
            let lists = fields.iter().filter(|(name, _)| name.starts_with("list:"));
            let lists: Vec<_> = lists.filter_map(|(_, name)| name.as_str()).collect();
            let row = [
                get("title"),
                get("author"),
                get("isbn"),
                rating.to_string(),
                date("finished"),
                date("added"),
                shelf.map_or("", |(name, _)| name).into(),
                lists.join(", "),
                get("review"),
                get("notes"),
            ];
            writer.write_record(row.map(without_formula))?;
        }
        Ok(String::from_utf8(writer.into_inner()?)?)
    }

    /// Everything in the library except what was removed, by the id of each item.
    pub fn export_json(&self) -> Result<String> {
        let mut items = Map::new();
        for (item, fields) in self.everything()? {
            let fields = fields.into_iter().map(|(name, (_, value))| (name, value));
            let fields: Fields = fields.filter(|(_, value)| !value.is_null()).collect();
            if !fields.is_empty() && fields.get("removed") != Some(&true.into()) {
                items.insert(item, fields.into());
            }
        }
        Ok(serde_json::to_string_pretty(&items)?)
    }
}

impl CalibreBook {
    fn source(&self, library: &Path, is_copied: bool) -> Option<Source> {
        let files = FORMATS.iter().filter_map(|format| {
            let name = self.files.get(*format)?;
            let name = format!("{name}.{}", format.to_lowercase());
            let path = library.join(&self.folder).join(name).canonicalize().ok()?;
            // The database can name any path, also one with `..` or a link.
            path.starts_with(library).then_some(path)
        });
        files
            .filter_map(|path| {
                let hash = sha256(&read(&path, MAX_BOOK).ok()?);
                Some(Source {
                    path,
                    hash,
                    is_copied,
                    about: Fields::new(),
                })
            })
            .next()
    }
}

fn calibre_book(row: &Row) -> Result<CalibreBook> {
    let names = |column| -> Result<Vec<String>> {
        Ok(serde_json::from_str(&row.get::<_, String>(column)?)?)
    };
    let isbn: Option<String> = row.get(4)?;
    // Calibre counts half stars.
    let rating = row.get::<_, Option<i64>>(5)?.unwrap_or(0).clamp(0, 10);
    let added = row.get::<_, Option<i64>>(2)?.filter(|time| *time > 0);
    let mut fields = fields(json!({
        "title": row.get::<_, String>(0)?,
        // Calibre writes a comma in a name as `|`.
        "author": names(3)?.join(", ").replace('|', ","),
        "isbn": isbn.and_then(|isbn| isbn13(&isbn)),
        "rating": (rating + 1) / 2,
        "added": added,
    }));
    if let Some(series) = row.get::<_, Option<String>>(8)? {
        fields.insert("series".into(), series.into());
        let volume: Option<i64> = row.get(9)?;
        fields.insert("volume".into(), volume.into());
    }
    fields.extend(names(6)?.iter().map(|name| tag(name)));
    Ok(CalibreBook {
        fields,
        added,
        folder: row.get(1)?,
        files: serde_json::from_str(&row.get::<_, String>(7)?)?,
    })
}

fn csv_book(cells: &HashMap<&str, &str>) -> Fields {
    let get = |names: &[&str]| {
        let cell = names.iter().find_map(|name| cells.get(name));
        let cell = cell.map_or("", |cell| cell.trim());
        let quoted = cell.strip_prefix('\'');
        quoted
            .filter(|it| it.starts_with(FORMULA_STARTS))
            .unwrap_or(cell)
    };
    let status = get(&["exclusive shelf", "read status"]).to_lowercase();
    let shelf = SHELF_NAMES.iter().find(|(name, _)| *name == status);
    let shelf = shelf.map_or("Want", |(_, shelf)| shelf);
    let finished = date(get(&["date read", "last date read"]));
    let rating = get(&["my rating", "star rating"]).parse().unwrap_or(0.0);
    let isbn = ["isbn13", "isbn", "isbn/uid"].map(|name| isbn13(get(&[name])));
    let mut review = get(&["my review", "review"]).to_owned();
    for line_break in ["<br/>", "<br />", "<br>"] {
        review = review.replace(line_break, "\n");
    }

    let mut book = fields(json!({
        "title": get(&["title"]),
        "author": get(&["author", "authors"]).split(',').next(),
        "isbn": isbn.into_iter().flatten().next(),
        "shelf": shelf,
        "rating": f64::round(rating).clamp(0.0, 5.0) as i64,
        "finished": finished.filter(|_| shelf == "Read"),
        "added": date(get(&["date added"])),
        "review": review.trim(),
        "notes": get(&["private notes"]),
    }));
    let is_list = |name: &&str| {
        let name = name.trim().to_lowercase();
        !name.is_empty() && SHELF_NAMES.iter().all(|(status, _)| *status != name)
    };
    let lists = get(&["bookshelves", "tags"]).split(',').filter(is_list);
    book.extend(lists.map(list));
    book
}

fn date(text: &str) -> Option<i64> {
    let day = Date::strptime(DATE, text).ok()?;
    let start = day.to_zoned_datetime(TimeZone::system()).ok()?;
    Some(start.timestamp().as_millisecond())
}

fn date_text(time: &Value) -> Option<String> {
    let time = Timestamp::from_millisecond(time.as_i64()?).ok()?;
    let day = time.to_zoned_datetime(TimeZone::system());
    Some(day.strftime(DATE).to_string())
}

/// Spreadsheets run a cell that starts like a formula.
fn without_formula(cell: String) -> String {
    match cell.starts_with(FORMULA_STARTS) {
        true => format!("'{cell}"),
        false => cell,
    }
}
