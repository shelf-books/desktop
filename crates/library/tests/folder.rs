// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use library::{Change, Library, Order};
use serde_json::{Value, json};
use std::{fs, path::Path};
use tempfile::TempDir;

const MARCH: i64 = 1_772_323_200_000;

struct Desk {
    folder: TempDir,
    library: Library,
}

impl Desk {
    fn new() -> Desk {
        let folder = TempDir::new().unwrap();
        let path = folder.path();
        let books = path.join("books");
        let library = Library::open(&path.join("library.db"), &books, "desk").unwrap();
        fs::create_dir(path.join("shared")).unwrap();
        Desk { folder, library }
    }

    fn shared(&self, name: &str) -> std::path::PathBuf {
        self.folder.path().join("shared").join(name)
    }

    /// Syncs with a phone that wrote `backup` and returns the file for it.
    fn sync(&mut self, backup: Value) -> Value {
        fs::write(self.shared("shelf-sync-phone.json"), backup.to_string()).unwrap();
        let unreadable = self.library.sync_folder(&self.shared("")).unwrap();
        assert!(unreadable.is_empty());
        written(&self.shared("shelf-sync-desk.json"))
    }

    fn set(&mut self, item: &str, set: Value) {
        let set = serde_json::from_value(set).unwrap();
        let item = item.into();
        let change = Change {
            item,
            set,
            time: None,
        };
        self.library.change(vec![change]).unwrap();
    }

    fn item(&self, item: &str) -> Value {
        self.library.store.item(item).unwrap().into()
    }
}

fn written(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

/// As Android writes it: fields with their default value are missing.
fn android() -> Value {
    json!({
        "entries": [
            {
                "work": 27, "shelf": "Read", "updated": MARCH, "title": "Tide",
                "author": "Mina Sato", "cover": 881, "rating": 4, "isbn": "9783161484100",
                "added": 1000, "libraryCover": { "source": 5, "isbn": "27/en" },
                "finished": 3000, "notes": "calm", "lists": ["Sea Side"],
                "formats": ["Ebook"], "pastReads": [{ "finished": 2000 }],
                "lentTo": "Kim", "lentOn": 5, "future": { "a": [1.5] }
            },
            { "work": -5, "shelf": "Reading", "updated": MARCH, "title": "Own" }
        ],
        "progress": {
            "27": { "file": "27.epub", "section": 3, "offset": 99, "page": 41,
                    "pages": 100, "read": 0.4 },
            "-5": { "file": "-5.pdf", "section": 7, "page": 7, "pages": 20 }
        },
        "activity": { "2026-03-01": 30, "../x": 4 },
        "dismissed": [8],
        "settings": { "margin": 16 },
        "bookmarks": { "-5": [{ "section": 7, "page": 7 }] },
        "highlights": { "27": [
            { "section": 3, "start": 5, "end": 9, "text": "The sea\nwas", "note": "!",
              "color": "Blue", "created": 77 }
        ] },
        "edited": { "27": MARCH, "-5": MARCH },
        "removed": { "9": MARCH },
        "covers": { "27": { "image": "https://shlf.bid/b/27/en/640.avif", "time": 6 } },
        "words": [{ "word": "Moss", "language": "en", "work": 27, "updated": MARCH,
                    "dueDay": 20000, "hint": "h" }]
    })
}

#[test]
fn reads_what_android_writes() {
    let mut desk = Desk::new();
    desk.sync(android());

    let tide = desk.item("work:27");
    let expected = json!({
        "title": "Tide", "author": "Mina Sato", "shelf": "Read", "rating": 4,
        "isbn": "9783161484100", "added": 1000, "finished": 3000, "notes": "calm",
        "list:sea side": "Sea Side", "format:Ebook": true, "read:2000": 0,
        "lentTo": "Kim", "lentOn": 5,
        "coverUrl": "https://shlf.bid/b/27/en/640.avif",
        "position": { "offset": 0, "quote": "", "part": 0.4 },
        "folder": {
            "cover": 881, "libraryCover": { "source": 5, "isbn": "27/en" },
            "lentTo": "Kim", "lentOn": 5, "future": { "a": [1.5] }
        }
    });
    assert_eq!(tide, expected);
    assert_eq!(
        desk.item("book:5")["position"],
        json!({ "page": 7, "pages": 20 })
    );
    assert_eq!(desk.item("work:8"), json!({ "dismissed": true }));
    assert_eq!(desk.item("work:9"), json!({ "removed": true }));
    let word = desk.item("word:en:moss");
    assert_eq!(
        (&word["word"], &word["book"]),
        (&"Moss".into(), &"work:27".into())
    );

    let highlights = desk.library.marks("highlight", "work:27").unwrap();
    let [(id, highlight)] = &highlights[..] else {
        panic!("{highlights:?}");
    };
    // SHA-256 of "work:27\n3\n5\n9\nThe sea\nwas".
    assert_eq!(id, "highlight:8a18302feb4de660b18f95a0da0a5821");
    assert_eq!(highlight["start"]["quote"], "Theseawas");
    assert_eq!(highlight["note"], "!");
    let bookmarks = desk.library.marks("bookmark", "book:5").unwrap();
    assert_eq!(
        bookmarks[0].1["position"],
        json!({ "page": 7, "pages": 20 })
    );
    assert_eq!(
        desk.library.days().unwrap().into_iter().collect::<Vec<_>>(),
        [("2026-03-01".to_owned(), 30)]
    );
}

#[test]
fn gives_back_what_android_wrote() {
    let mut desk = Desk::new();
    let phone = android();
    let ours = desk.sync(phone.clone());

    let entries = ours["entries"].as_array().unwrap();
    let tide = entries.iter().find(|entry| entry["work"] == 27).unwrap();
    for (name, value) in phone["entries"][0].as_object().unwrap() {
        if name != "pastReads" {
            assert_eq!(&tide[name], value, "{name}");
        }
    }
    assert_eq!(
        tide["pastReads"],
        json!([{ "started": 0, "finished": 2000 }])
    );
    assert!(entries.iter().any(|entry| entry["work"] == -5));
    assert_eq!(ours["removed"], phone["removed"]);
    assert_eq!(ours["dismissed"], phone["dismissed"]);
    assert_eq!(ours["covers"], phone["covers"]);
    assert_eq!(ours["activity"], json!({ "2026-03-01": 30 }));
    for (name, value) in phone["words"][0].as_object().unwrap() {
        assert_eq!(&ours["words"][0][name], value, "{name}");
    }
    for unsafe_to_write in ["edited", "progress", "highlights", "bookmarks", "settings"] {
        assert!(ours.get(unsafe_to_write).is_none(), "{unsafe_to_write}");
    }

    let path = desk.shared("shelf-sync-desk.json");
    let before = fs::metadata(&path).unwrap().modified().unwrap();
    desk.sync(ours);
    desk.sync(phone);
    assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), before);
}

#[test]
fn the_newest_entry_wins_as_a_whole() {
    let mut desk = Desk::new();
    let mut phone = android();
    desk.sync(phone.clone());
    desk.set("work:27", json!({ "rating": 1, "file": "ab" }));
    let ours = desk.sync(phone.clone());
    let tide = &ours["entries"][1];
    assert_eq!((&tide["work"], &tide["rating"]), (&27.into(), &1.into()));
    assert_eq!(tide["future"], json!({ "a": [1.5] }));

    let later = tide["updated"].as_i64().unwrap() + 1;
    phone["entries"][0] =
        json!({ "work": 27, "shelf": "Read", "updated": later, "title": "Tide" });
    desk.sync(phone.clone());
    let tide = desk.item("work:27");
    for cleared in ["rating", "notes", "list:sea side", "format:Ebook", "lentTo"] {
        assert_eq!(tide[cleared], Value::Null, "{cleared}");
    }
    assert_eq!(tide["file"], "ab");
}

#[test]
fn removals_go_both_ways() {
    let mut desk = Desk::new();
    let mut phone = android();
    desk.sync(phone.clone());
    desk.set("book:5", json!({ "removed": true }));
    let ours = desk.sync(phone.clone());
    assert!(ours["removed"]["-5"].as_i64().unwrap() > MARCH);
    assert_eq!(ours["entries"].as_array().unwrap().len(), 1);

    phone["entries"] = json!([]);
    phone["removed"] = json!({ "27": MARCH + 1 });
    desk.sync(phone.clone());
    assert!(desk.library.shelf(Order::Added).unwrap().books.is_empty());

    phone["entries"] = json!([
        { "work": 27, "shelf": "Want", "updated": MARCH + 2, "title": "Tide" }
    ]);
    desk.sync(phone);
    assert_eq!(desk.library.shelf(Order::Added).unwrap().books.len(), 1);
}

#[test]
fn highlights_follow_the_phone_but_own_ones_stay() {
    let mut desk = Desk::new();
    let mut phone = android();
    desk.sync(phone.clone());
    let own = json!({ "book": "work:27", "text": "own" });
    desk.set("highlight:own", own);
    let marks = |desk: &Desk| desk.library.marks("highlight", "work:27").unwrap();

    phone["highlights"]["27"][0]["note"] = "changed".into();
    phone["edited"]["27"] = (MARCH + 1).into();
    desk.sync(phone.clone());
    assert!(
        marks(&desk)
            .iter()
            .any(|(_, mark)| mark["text"] != "own" && mark["note"] == "changed")
    );

    let all = std::mem::take(&mut phone["highlights"]);
    phone["highlights"] = json!({});
    phone["edited"]["27"] = (MARCH + 2).into();
    desk.sync(phone.clone());
    assert_eq!(marks(&desk).len(), 1);

    phone["highlights"] = all;
    phone["edited"]["27"] = (MARCH + 3).into();
    desk.sync(phone.clone());
    let restored = marks(&desk);
    assert_eq!(restored.len(), 2);

    let (id, _) = restored
        .iter()
        .find(|(_, mark)| mark["text"] != "own")
        .unwrap();
    desk.set(id, json!({ "removed": true }));
    phone["edited"]["27"] = (MARCH + 4).into();
    desk.sync(phone);
    assert_eq!(marks(&desk).len(), 1, "removed here");
}

#[test]
fn books_linked_on_the_phone_become_one() {
    let mut desk = Desk::new();
    let mut phone = android();
    desk.sync(phone.clone());
    desk.set("book:5", json!({ "file": "ab", "fileType": "epub" }));

    let later = i64::MAX / 2;
    phone["entries"][1] =
        json!({ "work": 42, "shelf": "Reading", "updated": later, "title": "Own" });
    phone["linked"] = json!({ "-5": 42 });
    phone["removed"] = json!({ "-5": later });
    let bookmarks = phone["bookmarks"]["-5"].take();
    phone["bookmarks"] = json!({ "42": bookmarks });
    phone["progress"] = json!({});
    phone["edited"] = json!({ "42": MARCH });
    let ours = desk.sync(phone.clone());

    assert_eq!(desk.library.shelf(Order::Added).unwrap().books.len(), 2);
    assert_eq!(desk.item("work:42")["file"], "ab");
    assert_eq!(desk.item("work:42")["fileType"], "epub");
    assert!(!ours.to_string().contains("fileType"));
    assert_eq!(desk.item("book:5")["same"], "work:42");
    assert_eq!(desk.library.marks("bookmark", "work:42").unwrap().len(), 1);
    assert_eq!(ours["linked"], json!({ "-5": 42 }));
    assert!(ours["removed"]["-5"].is_i64());
}

#[test]
fn a_linked_book_takes_a_position_only_with_its_file() {
    let position = json!({ "page": 3, "pages": 9 });
    let own = json!({ "file": "cd", "fileType": "epub" });
    let same = json!({ "file": "ab", "fileType": "pdf" });
    let none = json!({});
    for (known, is_taken) in [(own, false), (same, true), (none, true)] {
        let mut desk = Desk::new();
        desk.set("work:42", json!({ "title": "Own" }));
        desk.set("work:42", known.clone());
        let other = json!({
            "title": "Own", "file": "ab", "fileType": "pdf", "position": position,
        });
        desk.set("book:5", other);
        desk.sync(json!({ "linked": { "-5": 42 }, "removed": { "-5": i64::MAX / 2 } }));

        let book = desk.item("work:42");
        assert_eq!(desk.item("book:5")["same"], "work:42");
        assert_eq!(book.get("position"), is_taken.then_some(&position));
        assert_eq!(book["file"], if is_taken { "ab" } else { "cd" });
        assert_eq!(book["fileType"], if is_taken { "pdf" } else { "epub" });
        assert_eq!(desk.item("book:5")["position"], position);
    }
}

#[test]
fn pages_do_not_grow_by_syncing() {
    let mut desk = Desk::new();
    desk.set("day:2026-03-01:desk", json!({ "pages": 10 }));
    let ours = desk.sync(android());
    assert_eq!(ours["activity"]["2026-03-01"], 30);

    desk.set("day:2026-03-01:desk", json!({ "pages": 15 }));
    let ours = desk.sync(android());
    assert_eq!(ours["activity"]["2026-03-01"], 35);
    let mut phone = android();
    phone["activity"] = ours["activity"].clone();
    assert_eq!(desk.sync(phone)["activity"]["2026-03-01"], 35);
}

#[test]
fn names_of_borrowers_leave_only_if_the_phone_wrote_them() {
    let mut desk = Desk::new();
    let mut phone = android();
    phone["entries"][0]["lentTo"] = Value::Null;
    desk.sync(phone.clone());
    desk.set("work:27", json!({ "lentTo": "Robin" }));
    let ours = desk.sync(phone.clone());
    assert!(!ours.to_string().contains("Robin"));

    phone["entries"][0]["updated"] = (i64::MAX / 2).into();
    desk.sync(phone);
    assert_eq!(desk.item("work:27")["lentTo"], "Robin");
}

#[test]
fn takes_pictures_and_only_known_addresses() {
    let mut desk = Desk::new();
    fs::write(desk.shared("shelf-cover-27-cover-5"), "picture").unwrap();
    fs::write(desk.shared("../secret"), "secret").unwrap();
    let covers = [
        (1, "https://tracker.example/pixel.png"),
        (2, "https://shlf.bid.tracker.example/a"),
        (3, "../secret"),
        (4, "4-cover-../../secret"),
        (27, "27-cover-5"),
    ];
    let covers = covers
        .map(|(work, image)| (work.to_string(), json!({ "image": image, "time": 5 })));
    desk.sync(json!({ "covers": covers.into_iter().collect::<serde_json::Map<_, _>>() }));

    for work in 1..5 {
        assert_eq!(desk.item(&format!("work:{work}")), json!({}));
    }
    let hash = desk.item("work:27")["cover"].as_str().unwrap().to_owned();
    let picture = desk.folder.path().join("library.covers").join(hash);
    assert_eq!(fs::read_to_string(picture).unwrap(), "picture");
}

#[test]
fn broken_files_are_named_and_change_nothing() {
    let mut desk = Desk::new();
    desk.set("work:1", json!({ "title": "One" }));
    fs::write(
        desk.shared("shelf-sync-half.json"),
        r#"{"entries":[{"work":1"#,
    )
    .unwrap();
    fs::write(desk.shared("shelf-sync-a b.json"), "ignored").unwrap();
    let deep = "[".repeat(100_000);
    fs::write(desk.shared("shelf-sync-deep.json"), deep).unwrap();

    let mut unreadable = desk.library.sync_folder(&desk.shared("")).unwrap();
    unreadable.sort();
    assert_eq!(unreadable, ["shelf-sync-deep.json", "shelf-sync-half.json"]);
    assert_eq!(desk.library.shelf(Order::Added).unwrap().books.len(), 1);
    let ours = written(&desk.shared("shelf-sync-desk.json"));
    assert_eq!(ours["entries"][0]["shelf"], "Want");
}

#[test]
fn bookmarks_with_only_a_page_stay_apart() {
    let mut desk = Desk::new();
    let mut phone = android();
    phone["bookmarks"]["-5"] = json!([{ "page": 3 }, { "section": 7, "page": 7 }]);
    desk.sync(phone);

    let bookmarks = desk.library.marks("bookmark", "book:5").unwrap();
    let mut ids: Vec<_> = bookmarks.iter().map(|(id, _)| id.as_str()).collect();
    ids.sort_unstable();
    // SHA-256 of "book:5\n3\n0" and "book:5\n7\n0".
    let mut expected = [
        "bookmark:2ab0341817060c18b48be5f787457eb8",
        "bookmark:9b0564779d278bd006174ba0058f3b89",
    ];
    expected.sort_unstable();
    assert_eq!(ids, expected);
}
