// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use library::{Catalogue, Change, Library, Own, Reason, Suggestion};
use reader::books::FORMAT;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs, path::Path, sync::Arc};

const BOOKS: &[u8] = include_bytes!("catalogue/books.bin");

/// The books of a library with these items.
fn own_books(folder: &Path, items: &[(&str, Value)]) -> Vec<Own> {
    let mut library =
        Library::open(&folder.join("library.db"), &folder.join("books"), "desk").unwrap();
    let changes = items.iter().map(|(item, set)| Change {
        item: item.to_string(),
        set: serde_json::from_value(set.clone()).unwrap(),
        time: None,
    });
    library.change(changes.collect()).unwrap();
    library.own_books().unwrap()
}

fn catalogue(folder: &Path) -> Catalogue {
    let (cache, books) = (folder.join("cache"), folder.join("catalogue"));
    Catalogue::open(cache, books, Arc::new(true.into()))
}

fn keep_answer(folder: &Path, path: &str, answer: Value) {
    let name = hex::encode(Sha256::digest(format!("{path}\n")));
    fs::create_dir_all(folder.join("cache")).unwrap();
    let file = folder.join("cache").join(name + ".json");
    fs::write(file, answer.to_string()).unwrap();
}

fn ids(found: &[Suggestion]) -> Vec<u32> {
    found.iter().map(|it| it.book.id).collect()
}

fn book(id: u32, author: &str, reason: Value) -> Value {
    json!({
        "id": id, "language": "en", "title": format!("Book {id}"),
        "authors": [{ "id": 1, "name": author }], "reason": reason,
    })
}

#[test]
fn own_books_are_those_the_user_has_or_dismissed() {
    let folder = tempfile::tempdir().unwrap();
    let own = own_books(
        folder.path(),
        &[
            (
                "work:1",
                json!({ "title": "One", "shelf": "Read", "language": "EN-us" }),
            ),
            ("work:2", json!({ "title": "Two", "removed": true })),
            ("work:3", json!({ "dismissed": true })),
            ("work:4", json!({ "title": "Four", "same": "book:5" })),
            (
                "book:5",
                json!({ "title": "Five", "rating": 4, "added": 7 }),
            ),
        ],
    );

    let of = |own: &Own| (own.reading.id, own.title.clone(), own.reading.dismissed);
    let expected = [
        (1, "One".into(), false),
        (3, "".into(), true),
        (4, "Five".into(), false),
    ];
    assert_eq!(own.iter().map(of).collect::<Vec<_>>(), expected);
    assert_eq!(own[0].language, "en");
    assert_eq!((own[2].reading.rating, own[2].reading.time), (4, 7));
}

#[test]
fn suggests_from_the_downloaded_catalogue_without_internet() {
    let folder = tempfile::tempdir().unwrap();
    let folder = folder.path();
    let release = folder.join("catalogue/catalogue-2026-11-05");
    fs::create_dir_all(&release).unwrap();
    fs::write(release.join("books.bin"), BOOKS).unwrap();
    let hash = hex::encode(Sha256::digest(BOOKS));
    let index = json!({
        "format": FORMAT, "release": "2026-11-05", "size": BOOKS.len(),
        "sha256": hash, "parts": ["books.bin"], "part_sha256": [hash],
    });
    fs::write(release.join("books.json"), index.to_string()).unwrap();
    let read = json!({ "title": "Mine", "shelf": "Read", "language": "de" });
    let own = own_books(folder, &[("work:10", read)]);

    let found = catalogue(folder).recommend(&own, "en", 5).unwrap();

    let next = Reason::Next {
        series: "Harry-Potter-Reihe".into(),
        after: "Mine".into(),
    };
    assert_eq!((found[0].book.id, &found[0].reason), (11, &next));
    assert!(
        found
            .iter()
            .all(|it| it.book.language == "de" && it.book.id != 10)
    );
}

#[test]
fn merges_the_answers_about_each_liked_book() {
    let folder = tempfile::tempdir().unwrap();
    let folder = folder.path();
    let own = own_books(
        folder,
        &[
            (
                "work:1",
                json!({ "title": "One", "author": "Ann", "added": 2 }),
            ),
            (
                "work:2",
                json!({ "title": "Two", "author": "Bo", "added": 1 }),
            ),
            ("work:3", json!({ "title": "Bad", "rating": 1 })),
        ],
    );
    let sea = json!({ "kind": "alike", "to": 1, "tags": ["sea"] });
    let next = json!({ "kind": "next", "series": "Tides", "after": 1 });
    let one = [
        book(20, "Ann", next),
        book(2, "Bo", sea.clone()),
        book(21, "Cy", sea.clone()),
        book(22, "Bo", sea),
    ];
    let two = [book(30, "Di", Value::Null), book(31, "Cy", Value::Null)];
    keep_answer(
        folder,
        "recommend?ids=1&language=en",
        json!({ "results": one }),
    );
    keep_answer(
        folder,
        "recommend?ids=2&language=en",
        json!({ "results": two }),
    );
    let sea = json!({ "slug": "sea", "label": "The Sea" });
    keep_answer(folder, "tags?language=en", json!({ "results": [sea] }));

    let found = catalogue(folder).recommend(&own, "en", 9).unwrap();

    assert_eq!(ids(&found), [20, 30, 21], "own books and authors stay out");
    let alike = |to: &str, topics: &[&str]| Reason::Alike {
        to: to.into(),
        topics: topics.iter().map(|it| it.to_string()).collect(),
    };
    assert_eq!(found[1].reason, alike("Two", &[]));
    assert_eq!(found[2].reason, alike("One", &["The Sea"]));
}
