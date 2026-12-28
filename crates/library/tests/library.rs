// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use jiff::{civil::Date, tz::TimeZone};
use library::{
    About, Change, Cover, FileState, Found, Kind, Library, Order, PAGES_A_DAY, SETTLED,
    Sort, Statistics, Store, Tag, View, Watch, find_books, list, markdown, matches,
    new_item, replace_file,
};
use rusqlite::Connection;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::{Path, PathBuf},
    time::Instant,
};
use tempfile::TempDir;

fn open(folder: &TempDir) -> Library {
    let path = folder.path();
    Library::open(&path.join("library.db"), &path.join("books"), "desk").unwrap()
}

fn new_library() -> (TempDir, Library) {
    let folder = TempDir::new().unwrap();
    let library = open(&folder);
    (folder, library)
}

fn set(library: &mut Library, item: &str, set: Value) {
    let set = serde_json::from_value(set).unwrap();
    let item = item.into();
    let change = Change {
        item,
        set,
        time: None,
    };
    library.change(vec![change]).unwrap();
}

fn nothing(_: &str, _: &str, _: &str) -> Option<Found> {
    None
}

fn found(id: u32, title: &str, author: &str) -> Option<Found> {
    let authors = json!([{ "id": 1, "name": author }]);
    let book = json!({ "id": id, "language": "de", "title": title, "authors": authors });
    Some(serde_json::from_value(book).unwrap())
}

fn write(folder: &TempDir, name: &str, content: &str) -> PathBuf {
    let path = folder.path().join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, content).unwrap();
    path
}

fn add(library: &mut Library, path: &Path) -> String {
    let mut added = library.add(&[path.into()], &nothing).unwrap();
    added.remove(0).unwrap()
}

fn titles(library: &Library, query: &str) -> Vec<String> {
    let shelf = library.shelf(Order::Added).unwrap();
    let found = shelf.search(query).into_iter();
    found
        .map(|index| shelf.books[index].title.clone())
        .collect()
}

fn sha256(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn field(library: &Library, item: &str, name: &str) -> Value {
    let mut fields = library.store.item(item).unwrap();
    fields.remove(name).unwrap_or_default()
}

#[test]
fn search_needs_every_word_without_case_and_accents() {
    let (_folder, mut library) = new_library();
    let books = [
        ("Straße nach Łódź", "Zoë Müller"),
        ("Silent Garden", "Ada Lindholm"),
        ("Garden of Paper", "Jonas Weber"),
        ("Ελλάδα", "Jose\u{301} Søren"),
        ("モモ", "ミヒャエル・エンデ"),
    ];
    for (number, (title, author)) in books.iter().enumerate() {
        let fields = json!({ "title": title, "author": author });
        set(&mut library, &format!("work:{}", number + 1), fields);
    }
    set(&mut library, "word:en:garden", json!({ "title": "Garden" }));

    assert_eq!(titles(&library, "LODZ strasse zoe"), ["Straße nach Łódź"]);
    assert_eq!(
        titles(&library, "garden"),
        ["Silent Garden", "Garden of Paper"]
    );
    assert_eq!(titles(&library, "weber GARDEN"), ["Garden of Paper"]);
    assert_eq!(titles(&library, "ελλαδα josé soren"), ["Ελλάδα"]);
    assert_eq!(titles(&library, "モモ"), ["モモ"]);
    assert_eq!(titles(&library, "lindholm garden\nof"), [""; 0]);
    assert_eq!(titles(&library, " ").len(), books.len());
}

#[test]
fn hides_removed_and_merged_books() {
    let (_folder, mut library) = new_library();
    set(&mut library, "work:1", json!({ "title": "One" }));
    set(
        &mut library,
        "work:2",
        json!({ "title": "Two", "rating": 2 }),
    );
    set(
        &mut library,
        "book:3",
        json!({ "title": "2", "rating": 5, "notes": "n" }),
    );
    set(
        &mut library,
        "highlight:a",
        json!({ "book": "book:3", "text": "x" }),
    );
    set(&mut library, "work:1", json!({ "removed": true }));
    library.merge(&["book:3".into()], "work:2").unwrap();

    assert_eq!(titles(&library, ""), ["Two"]);
    let two = library.store.item("work:2").unwrap();
    let expected = json!({ "title": "Two", "rating": 2, "notes": "n" });
    assert_eq!(Value::from(two), expected);
    assert_eq!(library.marks("highlight", "work:2").unwrap().len(), 1);

    set(&mut library, "work:2", json!({ "same": "book:3" }));
    assert_eq!(titles(&library, ""), ["2"], "merged in both directions");
}

#[test]
fn undo_takes_back_one_step_after_the_other() {
    let (_folder, mut library) = new_library();
    set(
        &mut library,
        "work:1",
        json!({ "title": "One", "rating": 3 }),
    );
    set(
        &mut library,
        "work:1",
        json!({ "rating": 5, "notes": "good" }),
    );
    let highlight = new_item("highlight").unwrap();
    let mark = json!({ "book": "work:1", "text": "x" });
    set(&mut library, &highlight, mark);
    assert_eq!(library.marks("highlight", "work:1").unwrap().len(), 1);

    assert!(library.undo().unwrap());
    assert!(library.marks("highlight", "work:1").unwrap().is_empty());
    assert!(library.undo().unwrap());
    let one = Value::from(library.store.item("work:1").unwrap());
    assert_eq!(one, json!({ "title": "One", "rating": 3 }));
    assert!(library.undo().unwrap());
    assert!(titles(&library, "").is_empty());
    assert!(!library.undo().unwrap());
}

#[test]
fn undo_skips_what_changed_nothing_and_takes_steps_of_another() {
    let (folder, mut library) = new_library();
    set(&mut library, "work:1", json!({ "title": "One" }));
    set(
        &mut library,
        "work:1",
        json!({ "title": "One", "notes": null }),
    );

    let mut other = open(&folder);
    set(&mut other, "work:2", json!({ "title": "Two" }));
    set(&mut other, "work:3", json!({ "title": "Three" }));
    library.take_steps(other);

    assert_eq!(titles(&library, "").len(), 3);
    assert!(library.undo().unwrap());
    assert_eq!(titles(&library, ""), ["One"]);
    assert!(library.undo().unwrap());
    assert!(titles(&library, "").is_empty());
}

#[test]
fn sorts_books_by_the_words_people_look_for() {
    let (_folder, mut library) = new_library();
    let books = [
        ("élan", "Jonas Weber", "Read", 3),
        ("Zoo", "Ende, Michael", "Reading", 1),
        ("Dune", "Clara Novak, Ada Ahl", "", 2),
    ];
    for (number, (title, author, shelf, added)) in books.iter().enumerate() {
        let fields = json!({
            "title": title, "author": author, "shelf": shelf, "added": added
        });
        set(&mut library, &format!("work:{number}"), fields);
    }

    let sorted = |order| {
        let books = library.shelf(order).unwrap().books.into_iter();
        books.map(|book| book.title).collect::<Vec<_>>()
    };
    assert_eq!(sorted(Order::Added), ["élan", "Dune", "Zoo"]);
    assert_eq!(sorted(Order::Title), ["Dune", "élan", "Zoo"]);
    assert_eq!(sorted(Order::Author), ["Zoo", "Dune", "élan"]);
    assert_eq!(sorted(Order::Shelf), ["Zoo", "élan", "Dune"]);
}

#[test]
fn covers_never_leave_the_library() {
    let (folder, mut library) = new_library();
    let path = write(&folder, "One.txt", "text");
    let book = add(&mut library, &path);
    let foreign =
        json!({ "cover": "../library.db", "coverUrl": "https://evil.example/" });
    set(&mut library, &book, foreign);
    assert!(matches!(
        library.covers(&book, "").unwrap()[..],
        [Cover::Book(_)]
    ));

    set(&mut library, &book, json!({ "cover": "" }));
    assert_eq!(library.covers(&book, "").unwrap().len(), 1);

    let fields = json!({ "language": "de-AT", "cover": "ab12" });
    set(&mut library, "work:7", fields);
    let covers = library.covers("work:7", "").unwrap();
    let [Cover::Picture(_), Cover::Online(address)] = &covers[..] else {
        panic!("the chosen picture comes first");
    };
    assert_eq!(address, "https://shlf.bid/book/7/de/320.avif");
}

#[test]
fn takes_over_all_books_of_another_library() {
    let (_here, mut library) = new_library();
    let (there, mut other) = new_library();
    set(
        &mut library,
        "work:1",
        json!({ "title": "Momo", "rating": 5 }),
    );
    set(
        &mut library,
        "work:2",
        json!({ "title": "Emma", "removed": true }),
    );
    set(&mut library, "work:3", json!({ "title": "Dune" }));

    let old = json!({ "title": "Old", "rating": 1, "notes": "Kept" });
    let old = Change {
        item: "work:1".into(),
        set: old.as_object().unwrap().clone(),
        time: Some(1000),
    };
    other.change(vec![old]).unwrap();
    set(&mut other, "work:2", json!({ "title": "Emma" }));
    set(
        &mut other,
        "work:3",
        json!({ "title": "Dune", "removed": true }),
    );
    set(
        &mut other,
        "work:4",
        json!({ "title": "Gone", "removed": true }),
    );
    set(
        &mut other,
        "work:5",
        json!({ "title": "Twin", "same": "work:4" }),
    );
    let outside = add(&mut other, &write(&there, "outside.txt", "Outside"));
    let cover = sha256(b"picture");
    fs::create_dir_all(other.picture_folder()).unwrap();
    fs::write(other.picture_folder().join(&cover), "picture").unwrap();

    library.take_over(&other).unwrap();

    assert_eq!(titles(&library, ""), ["outside", "Momo", "Emma", "Dune"]);
    assert_eq!(field(&library, "work:1", "rating"), 5);
    assert_eq!(field(&library, "work:1", "notes"), "Kept");
    assert_eq!(field(&library, "work:2", "removed"), Value::Null);
    let path = other.file(&outside).unwrap();
    assert!(path.is_some());
    assert_eq!(library.file(&outside).unwrap(), path);
    assert!(library.picture_folder().join(cover).exists());
}

#[test]
fn finds_books_in_folders() {
    let folder = TempDir::new().unwrap();
    let deep = write(&folder, "books/a/One.EPUB", "");
    write(&folder, "books/readme.txt", "");
    write(&folder, "books/bill.pdf", "");
    write(&folder, "books/letter.docx", "");
    let comic = write(&folder, "books/b/Two.cbz", "");
    let zipped = write(&folder, "books/b/Three.FB2.zip", "");
    write(&folder, "books/b/other.zip", "");
    let given = write(&folder, "Two.txt", "");

    let found = find_books(&[folder.path().join("books"), given.clone()]);

    assert_eq!(
        HashSet::from_iter(found),
        HashSet::from([deep, comic, zipped, given])
    );
}

#[test]
fn starts_reading_only_wanted_books() {
    let (_folder, mut library) = new_library();
    let wanted = json!({ "shelf": "Want", "started": 5, "finished": 9 });
    set(&mut library, "work:1", wanted);
    set(&mut library, "work:2", json!({ "shelf": "Abandoned" }));
    library.start_reading("work:1").unwrap();
    library.start_reading("work:2").unwrap();

    assert_eq!(field(&library, "work:1", "shelf"), "Reading");
    assert_eq!(field(&library, "work:1", "read:9"), 5);
    assert_eq!(field(&library, "work:2", "shelf"), "Abandoned");
}

#[test]
fn keeps_lists_positions_and_pages() {
    let (_folder, mut library) = new_library();
    let lists = [list(" Zum  Lesen, bald "), list("ÄRZTE")];
    let lists: Map<_, _> = lists.into_iter().collect();
    set(&mut library, "work:1", lists.into());
    set(&mut library, "work:1", json!({ "title": "Momo" }));
    library
        .read_to("work:1", json!({ "page": 3, "pages": 9 }), 2)
        .unwrap();
    library
        .read_to("work:1", json!({ "page": 4, "pages": 9 }), 1)
        .unwrap();

    let shelf = library.shelf(Order::Added).unwrap();
    let is_on = |place| shelf.books[0].is_on(place);
    assert_eq!(
        ["", "list:ärzte", "list:sea"].map(is_on),
        [true, true, false]
    );

    let lists: Vec<_> = library.lists().unwrap().into_iter().collect();
    let expected = [
        ("list:zum lesen bald", "Zum Lesen bald"),
        ("list:ärzte", "ÄRZTE"),
    ];
    assert_eq!(lists, expected.map(|(key, name)| (key.into(), name.into())));
    assert_eq!(field(&library, "work:1", "position")["page"], 4);
    assert_eq!(library.days().unwrap().into_values().sum::<i64>(), 3);
}

#[test]
fn the_same_file_is_one_book_and_found_after_moving() {
    let (folder, mut library) = new_library();
    let path = write(&folder, "in/Momo.txt", "Beppo");
    let copy = write(&folder, "in/copy.txt", "Beppo");
    let book = add(&mut library, &path);

    // The first 4 bytes of the SHA-256 of the content.
    assert_eq!(book, "book:757190775");
    assert_eq!(add(&mut library, &copy), book);
    assert_eq!(titles(&library, ""), ["Momo"]);

    let books = folder.path().join("books").canonicalize().unwrap();
    let file = library.file(&book).unwrap().unwrap();
    assert_eq!(file, books.join("Unknown").join("Momo.txt"));
    assert!(path.exists());

    let moved = books.join("Other.txt");
    fs::rename(&file, &moved).unwrap();
    assert_eq!(library.file(&book).unwrap(), Some(moved.clone()));
    fs::write(&moved, "something else").unwrap();
    assert_eq!(library.file(&book).unwrap(), None);
}

#[test]
fn a_removed_book_comes_back_when_it_is_added_again() {
    let (folder, mut library) = new_library();
    let path = write(&folder, "Momo.txt", "Beppo");
    let book = add(&mut library, &path);
    set(&mut library, &book, json!({ "rating": 4, "removed": true }));
    assert!(titles(&library, "").is_empty());

    assert_eq!(add(&mut library, &path), book);
    assert_eq!(titles(&library, ""), ["Momo"]);
    assert_eq!(field(&library, &book, "rating"), 4);
}

#[test]
fn a_taken_number_gives_the_next_one() {
    let (folder, mut library) = new_library();
    let other = json!({ "title": "Other", "file": "00" });
    set(&mut library, "book:757190775", other);
    let path = write(&folder, "Momo.txt", "Beppo");
    assert_eq!(add(&mut library, &path), "book:757190776");

    // "Aa" and "BB" have the same hash code in Java, 2112.
    let list = write(&folder, "list.csv", "Title,Author\nAa,\nBB,\nAa,\n");
    let books = library.import_csv(&list, &nothing).unwrap();
    assert_eq!(books, ["book:2113", "book:2114", "book:2113"]);
}

#[test]
fn uses_the_number_of_the_catalogue_unless_it_has_another_file() {
    let (folder, mut library) = new_library();
    let files = ["one", "two"].map(|name| write(&folder, &format!("{name}.txt"), name));
    let find = |_: &str, _: &str, _: &str| found(7, "Momo", "Michael Ende");
    let added = library.add(&files, &find).unwrap();
    let added: Vec<_> = added.into_iter().map(Result::unwrap).collect();

    assert_eq!(added[0], "work:7");
    assert!(added[1].starts_with("book:"));
    assert_eq!(titles(&library, "michael"), ["Momo"]);
    assert!(library.undo().unwrap());
    assert!(titles(&library, "").is_empty(), "all files are one step");
}

#[test]
fn hostile_names_stay_inside_the_folder() {
    let names = [
        ("../../outside", "../.."),
        ("/etc/passwd", "C:\\Windows"),
        ("CON", "nul.txt"),
        ("a\0b\n<>:\"|?*", ". ."),
        ("", ""),
        ("Ends with dots... ", "Jr."),
        (&"ü".repeat(300), &"x".repeat(300)),
    ];
    let (folder, mut library) = new_library();
    let books = folder.path().join("books").canonicalize().unwrap();

    for (number, (title, author)) in names.into_iter().enumerate() {
        let path = write(&folder, "in/book.txt", &number.to_string());
        let find = |_: &str, _: &str, _: &str| found(number as u32 + 1, title, author);
        let book = library.add(&[path], &find).unwrap().remove(0).unwrap();
        let file = library.file(&book).unwrap().unwrap();

        let inside: Vec<_> = file.strip_prefix(&books).unwrap().iter().collect();
        assert_eq!(inside.len(), 2, "{file:?}");
        for name in inside {
            let name = name.to_str().unwrap();
            let stem = name.split('.').next().unwrap().to_lowercase();
            assert!(
                !name.contains(['/', '\\', ':', '\0', '\n', '?', '*']),
                "{name}"
            );
            assert!(!name.ends_with(['.', ' ']) && name.len() < 120, "{name}");
            assert!(!["con", "nul", ""].contains(&stem.as_str()), "{name}");
        }
    }
    let inside = fs::read_dir(folder.path()).unwrap();
    let names = inside.map(|entry| entry.unwrap().file_name().into_string().unwrap());
    assert!(names.into_iter().all(|name| !name.contains("outside")));
}

#[test]
fn files_with_the_same_name_do_not_replace_each_other() {
    let (folder, mut library) = new_library();
    let one = write(&folder, "one/Momo.txt", "one");
    let two = write(&folder, "two/Momo.txt", "two");
    let books = [add(&mut library, &one), add(&mut library, &two)];

    let read = |book: &String| {
        let path = library.file(book).unwrap().unwrap();
        fs::read_to_string(path).unwrap()
    };
    assert_ne!(books[0], books[1]);
    assert_eq!([read(&books[0]), read(&books[1])], ["one", "two"]);
}

#[test]
fn file_and_type_come_from_the_same_file() {
    let (folder, mut library) = new_library();
    let text = write(&folder, "in/Momo.TXT", "Beppo");
    let page = write(&folder, "in/Momo.html", "<p>Beppo</p>");
    let types = |library: &Library, book| {
        ["file", "fileType"].map(|name| field(library, book, name))
    };
    let first = add(&mut library, &text);
    let second = add(&mut library, &page);
    assert_eq!(field(&library, &first, "fileType"), "txt");
    let of_page = types(&library, &second);
    assert_eq!(of_page[1], "html");

    set(&mut library, "work:1", json!({ "title": "Momo" }));
    library
        .merge(std::slice::from_ref(&second), "work:1")
        .unwrap();
    assert_eq!(types(&library, "work:1"), of_page);

    set(&mut library, &first, json!({ "fileType": null }));
    let hash = field(&library, &first, "file");
    library.merge(&["work:1".into()], &first).unwrap();
    assert_eq!(types(&library, &first), [hash.clone(), Value::Null]);
    add(&mut library, &page);
    assert_eq!(types(&library, &first), [hash, Value::Null]);
}

#[test]
fn an_older_book_gets_its_type_when_it_is_found() {
    let (folder, mut library) = new_library();
    let path = write(&folder, "books/Momo.fb2.zip", "Beppo");
    let hash = "2d217896f1b3e6b4";
    set(
        &mut library,
        "work:1",
        json!({ "title": "Momo", "file": hash }),
    );
    assert_eq!(library.file("work:1").unwrap(), None);
    assert_eq!(field(&library, "work:1", "fileType"), Value::Null);

    set(&mut library, "work:1", json!({ "file": sha256(b"Beppo") }));
    let found = library.file("work:1").unwrap();
    assert_eq!(found, Some(path.canonicalize().unwrap()));
    assert_eq!(field(&library, "work:1", "fileType"), "fb2.zip");
}

#[test]
fn finds_only_files_of_the_library_by_hash() {
    let (folder, mut library) = new_library();
    let path = write(&folder, "Momo.txt", "Beppo");
    let book = add(&mut library, &path);
    let hash = sha256(b"Beppo");
    let moved = library
        .file(&book)
        .unwrap()
        .unwrap()
        .with_file_name("a.txt");
    fs::rename(library.file(&book).unwrap().unwrap(), &moved).unwrap();
    assert_eq!(library.find_file(&hash).unwrap(), Some(moved));

    let cover = sha256(b"picture");
    let picture = write(&folder, &format!("library.covers/{cover}"), "picture");
    assert_eq!(library.find_file(&cover).unwrap(), Some(picture));

    write(&folder, "books/private.txt", "private");
    write(&folder, "library.covers/ab", "");
    let upper = hash.to_uppercase();
    let foreign = sha256(b"private");
    for hash in [&foreign, &upper, "ab", "", "../library.db"] {
        assert_eq!(library.find_file(hash).unwrap(), None, "{hash}");
    }
}

#[test]
fn knows_what_only_other_devices_have() {
    let (folder, mut library) = new_library();
    let own = add(&mut library, &write(&folder, "in/Own.txt", "Own"));
    let [book, cover] = ["Momo", "picture"].map(|text| sha256(text.as_bytes()));
    let phone = Store::open(&folder.path().join("phone.db"), "phone").unwrap();
    let book_of = |item: &str, set: Value| Change {
        item: item.into(),
        set: set.as_object().unwrap().clone(),
        time: None,
    };
    let bad = json!({ "title": "Bad", "file": "../../x", "cover": "/etc/passwd" });
    let gone = json!({ "title": "Gone", "file": sha256(b"Gone"), "removed": true });
    let changes = vec![
        book_of(
            "work:1",
            json!({ "title": "Momo", "file": book, "cover": cover }),
        ),
        book_of("work:2", bad),
        book_of("work:3", gone),
    ];
    phone.set(changes).unwrap();
    let changes = phone.missing(&Default::default(), 9).unwrap();
    library.store.merge(&changes).unwrap();

    let wanted = |hash: &String| vec![("work:1".to_owned(), hash.clone())];
    assert_eq!(library.missing_files().unwrap(), wanted(&book));
    assert_eq!(library.missing_pictures().unwrap(), wanted(&cover));
    let state = |library: &Library, item: &str| {
        let checked = library.check().unwrap().into_iter();
        let mut states = checked.filter(|(book, _)| book.item == item);
        states.next().unwrap().1
    };
    assert_eq!(state(&library, "work:1"), FileState::Elsewhere);
    assert_eq!(state(&library, &own), FileState::Good);

    let arrived = write(&folder, "arrived", "Momo");
    let file = library.receive("work:1", &arrived).unwrap();
    fs::create_dir_all(library.picture_folder()).unwrap();
    fs::write(library.picture_folder().join(&cover), "picture").unwrap();
    assert_eq!(library.missing_pictures().unwrap(), []);
    assert_eq!(state(&library, "work:1"), FileState::Good);

    // Who deletes a file does not want it again.
    fs::remove_file(file).unwrap();
    assert_eq!(library.missing_files().unwrap(), []);
    assert!(matches!(state(&library, "work:1"), FileState::Bad(_)));
}

#[test]
fn receives_only_the_file_of_the_book() {
    let (folder, mut library) = new_library();
    let books = folder.path().join("books").canonicalize().unwrap();
    let path = write(&folder, "incoming", "Beppo");
    let book = |file: &str, ending: &str| {
        json!({
            "title": "../Momo", "author": "../..", "file": file, "fileType": ending
        })
    };
    let hash = sha256(b"Beppo");
    set(&mut library, "work:1", book(&sha256(b"other"), "txt"));
    assert!(library.receive("work:1", &path).is_err());
    assert!(path.exists());

    set(&mut library, "work:1", book(&hash, "../exe"));
    let received = library.receive("work:1", &path).unwrap();
    assert!(received.starts_with(&books));
    assert_eq!(received.strip_prefix(&books).unwrap().iter().count(), 2);
    assert!(received.to_str().unwrap().ends_with("Momo.txt"));
    assert_eq!(fs::read_to_string(&received).unwrap(), "Beppo");
    assert!(!path.exists());
    assert_eq!(library.file("work:1").unwrap(), Some(received.clone()));

    let again = write(&folder, "incoming", "Beppo");
    assert_eq!(library.receive("work:1", &again).unwrap(), received);
    assert!(library.receive("work:1", &received).is_err());
    assert!(received.exists());
}

#[test]
fn receives_files_with_a_missing_or_wrong_type() {
    let (folder, mut library) = new_library();
    let kindle = format!("{}BOOKMOBI", " ".repeat(60));
    let files = [
        ("%PDF-1.7", None, "pdf"),
        ("%PDF-1.8", Some("epub"), "pdf"),
        (&kindle, None, "mobi"),
        (&format!("{kindle}3"), Some("azw3"), "azw3"),
        ("<html>", None, "html"),
        ("<html> ", Some("txt"), "txt"),
        ("<?xml?><FictionBook>", None, "fb2"),
        ("Beppo", None, "txt"),
        ("Gigi", Some("epub"), "txt"),
    ];
    for (number, (content, named, ending)) in files.into_iter().enumerate() {
        let item = format!("work:{}", number + 1);
        let hash = sha256(content.as_bytes());
        let book = json!({ "title": "Momo", "file": hash, "fileType": named });
        set(&mut library, &item, book);
        let path = write(&folder, "incoming", content);

        let received = library.receive(&item, &path).unwrap();
        assert_eq!(received.extension().unwrap(), ending, "{content}");
        let kept = named.unwrap_or(ending);
        assert_eq!(field(&library, &item, "fileType"), kept, "{content}");
    }

    for content in ["Rar!\u{1a}\u{7}\0", "{\\rtf1 Beppo}", "PK broken"] {
        let hash = sha256(content.as_bytes());
        set(
            &mut library,
            "work:99",
            json!({ "title": "Momo", "file": hash }),
        );
        let path = write(&folder, "incoming", content);
        assert!(library.receive("work:99", &path).is_err(), "{content}");
        assert!(path.exists());
    }
}

#[test]
fn imports_goodreads_and_exports_the_same() {
    let (folder, mut library) = new_library();
    let goodreads = "Book Id,Title,Author,ISBN,ISBN13,My Rating,Date Read,Date Added,\
        Bookshelves,Exclusive Shelf,My Review,Private Notes\n\
        1,\"Salt, Paper\",Ada Lindholm,\"=\"\"316148410X\"\"\",\"=\"\"\"\"\",4,\
        2024/02/29,2023/12/31,\"read, Sea Side\",read,One<br/>two,\"=1+1\"\n\
        2,Quiet,\"Weber, Jonas\",,,0,,,to-read,to-read,,\n\
        3,,Nobody,,,0,,,,read,,\n4,Short\n";
    let path = write(&folder, "goodreads.csv", goodreads);
    let items = library.import_csv(&path, &nothing).unwrap();

    assert_eq!(items.len(), 3);
    let book = library.store.item(&items[0]).unwrap();
    assert_eq!(book["isbn"], "9783161484100");
    assert_eq!(
        (&book["rating"], &book["shelf"]),
        (&4.into(), &"Read".into())
    );
    assert_eq!(book["review"], "One\ntwo");
    assert_eq!(book["list:sea side"], "Sea Side");
    assert_eq!(library.lists().unwrap().len(), 1);
    assert_eq!(field(&library, &items[1], "author"), "Weber");
    assert!(field(&library, &items[1], "added").is_i64(), "has no date");

    let csv = library.export_csv().unwrap();
    assert!(csv.contains("2024/02/29,2023/12/31,read,Sea Side"), "{csv}");
    assert!(csv.contains(",'=1+1"), "{csv}");
    let (other, mut copy) = new_library();
    let path = write(&other, "shelf.csv", &csv);
    assert_eq!(copy.import_csv(&path, &nothing).unwrap().len(), 3);
    assert_eq!(copy.store.item(&items[0]).unwrap(), book);

    library
        .import_csv(&other.path().join("shelf.csv"), &nothing)
        .unwrap();
    assert_eq!(
        library.shelf(Order::Added).unwrap().books.len(),
        3,
        "imported twice"
    );
}

#[test]
fn imports_storygraph() {
    let (folder, mut library) = new_library();
    let storygraph = "\u{feff}Title,Authors,Contributors,ISBN/UID,Format,Read Status,\
        Date Added,Last Date Read,Dates Read,Star Rating,Review,Tags\n\
        Tide,\"Mina Sato, Ivo Marin\",,9783161484100,paperback,did-not-finish,2024/01/02,\
        ,,3.75,,\"sea, slow\"\n";
    let path = write(&folder, "storygraph.csv", storygraph);
    let find = |isbn: &str, _: &str, _: &str| {
        (isbn == "9783161484100").then(|| found(9, "Tide", "Mina Sato"))?
    };

    assert_eq!(library.import_csv(&path, &find).unwrap(), ["work:9"]);
    let book = library.store.item("work:9").unwrap();
    assert_eq!(book["shelf"], "Abandoned");
    assert_eq!(
        (&book["rating"], &book["author"]),
        (&4.into(), &"Mina Sato".into())
    );
    assert_eq!(library.lists().unwrap().len(), 2);

    let path = write(&folder, "other.csv", "a,b\n1,2\n");
    assert!(library.import_csv(&path, &nothing).is_err());
}

fn calibre(folder: &TempDir) -> PathBuf {
    let root = folder.path().join("calibre");
    fs::create_dir_all(root.join("Ada/Salt (1)")).unwrap();
    fs::write(root.join("Ada/Salt (1)/Salt.epub"), "epub").unwrap();
    fs::write(root.join("Ada/Salt (1)/Salt.pdf"), "pdf").unwrap();
    fs::write(folder.path().join("secret.txt"), "secret").unwrap();
    let database = Connection::open(root.join("metadata.db")).unwrap();
    database
        .execute_batch(
            "CREATE TABLE books (
                 id INTEGER PRIMARY KEY, title, path, timestamp, series_index
             );
             CREATE TABLE series (id INTEGER PRIMARY KEY, name);
             CREATE TABLE books_series_link (id INTEGER PRIMARY KEY, book, series);
             CREATE TABLE authors (id INTEGER PRIMARY KEY, name);
             CREATE TABLE books_authors_link (id INTEGER PRIMARY KEY, book, author);
             CREATE TABLE tags (id INTEGER PRIMARY KEY, name);
             CREATE TABLE books_tags_link (id INTEGER PRIMARY KEY, book, tag);
             CREATE TABLE ratings (id INTEGER PRIMARY KEY, rating);
             CREATE TABLE books_ratings_link (id INTEGER PRIMARY KEY, book, rating);
             CREATE TABLE identifiers (id INTEGER PRIMARY KEY, book, type, val);
             CREATE TABLE data (id INTEGER PRIMARY KEY, book, format, name);
             INSERT INTO books VALUES
                 (1, 'Salt', 'Ada/Salt (1)', '2024-01-02 03:04:05.678+00:00', 2.0),
                 (2, 'Trap', '..', '0101-01-01 00:00:00+00:00', 1.0);
             INSERT INTO series VALUES (1, 'Shores');
             INSERT INTO books_series_link VALUES (1, 1, 1);
             INSERT INTO authors VALUES (1, 'Ada Lindholm'), (2, 'Weber| Jonas');
             INSERT INTO books_authors_link VALUES (1, 1, 2), (2, 1, 1);
             INSERT INTO tags VALUES (1, 'Sea');
             INSERT INTO books_tags_link VALUES (1, 1, 1);
             INSERT INTO ratings VALUES (1, 9);
             INSERT INTO books_ratings_link VALUES (1, 1, 1);
             INSERT INTO identifiers VALUES (1, 1, 'isbn', '978-3-16-148410-0');
             INSERT INTO data VALUES
                 (1, 1, 'PDF', 'Salt'), (2, 1, 'EPUB', 'Salt'), (3, 2, 'TXT', 'secret');",
        )
        .unwrap();
    root
}

#[test]
fn imports_calibre_without_changing_it() {
    for copy in [false, true] {
        let (folder, mut library) = new_library();
        let root = calibre(&folder);
        let database = fs::read(root.join("metadata.db")).unwrap();
        let mut failed = Vec::new();
        let items = library
            .import_calibre(&root, copy, &nothing, &mut failed)
            .unwrap();
        assert_eq!(failed, ["Trap"]);

        let salt = library.store.item(&items[0]).unwrap();
        assert_eq!(salt["author"], "Weber, Jonas, Ada Lindholm");
        assert_eq!(
            (&salt["rating"], &salt["tag:sea"]),
            (&5.into(), &"Sea".into())
        );
        assert_eq!(
            (&salt["series"], &salt["volume"]),
            (&"Shores".into(), &2.into())
        );
        assert_eq!(salt["added"], 1_704_164_645_000_i64);
        assert_eq!(salt["isbn"], "9783161484100");

        let file = library.file(&items[0]).unwrap().unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "epub");
        assert_eq!(file.starts_with(root.canonicalize().unwrap()), !copy);
        assert_eq!(salt["fileType"], "epub");
        assert_eq!(field(&library, &items[1], "file"), Value::Null, "outside");

        assert_eq!(
            library
                .import_calibre(&root, copy, &nothing, &mut failed)
                .unwrap(),
            items
        );
        assert_eq!(library.shelf(Order::Added).unwrap().books.len(), 2);
        assert!(root.join("Ada/Salt (1)/Salt.epub").exists());
        assert_eq!(fs::read(root.join("metadata.db")).unwrap(), database);
    }
}

#[test]
fn json_has_everything_but_removed_items() {
    let (_folder, mut library) = new_library();
    set(
        &mut library,
        "work:1",
        json!({ "title": "One", "rating": 3 }),
    );
    set(&mut library, "work:1", json!({ "rating": null }));
    set(
        &mut library,
        "work:2",
        json!({ "title": "Two", "removed": true }),
    );

    let exported: Value = serde_json::from_str(&library.export_json().unwrap()).unwrap();
    assert_eq!(exported, json!({ "work:1": { "title": "One" } }));
}

#[test]
fn json_has_all_items_of_a_large_library() {
    let (_folder, mut library) = new_library();
    let notes = "a".repeat(1 << 20);
    for number in 1..=20 {
        let book = json!({ "title": "Book", "notes": notes });
        set(&mut library, &format!("work:{number}"), book);
    }

    let exported: Value = serde_json::from_str(&library.export_json().unwrap()).unwrap();
    assert_eq!(exported.as_object().unwrap().len(), 20);
}

#[test]
fn what_the_user_wrote_counts_more_than_the_catalogue() {
    let (folder, mut library) = new_library();
    let dune = json!({
        "title": "Dune", "author": "Frank Herbert", "language": "en-US", "rating": 5,
    });
    let mut change = |fields: Value| {
        set(&mut library, "work:7", fields);
        library.shelf(Order::Title).unwrap()
    };
    change(dune);
    let tag = |slug: &str, category: &str| Tag {
        slug: slug.into(),
        label: slug.to_uppercase(),
        category: category.into(),
    };
    let tags = vec![tag("space", "theme"), tag("fantasy", "genre")];
    let about = About {
        series: "Dune Saga".into(),
        volume: 1,
        tags: tags.iter().map(|tag| tag.slug.clone()).collect(),
        year: 1965,
        ..About::default()
    };
    let other = open(&folder);
    assert_eq!(other.unknown("en").unwrap(), [7]);
    other.learn("en", &[(7, (about, tags))]).unwrap();
    assert!(other.unknown("en").unwrap().is_empty());
    assert_eq!(
        other.unknown("de").unwrap(),
        [7],
        "labels are in one language"
    );

    let shelf = change(json!({}));
    let book = &shelf.books[0];
    let places = [
        "author:Frank Herbert",
        "series:Dune Saga",
        "category:fantasy",
        "tag:space",
        "language:en",
        "decade:1960",
        "rating:5",
    ];
    assert!(places.iter().all(|place| book.is_on(place)));
    assert!(!book.is_on("decade:1970"));
    assert_eq!(shelf.values(Kind::Category, &[0])[0].label, "FANTASY");
    assert_eq!(shelf.values(Kind::Tag, &[0]).len(), 1);
    assert_eq!(shelf.named("herb", 5)[0].value, "Frank Herbert");
    assert_eq!(shelf.search("saga"), [0]);

    let (own, name) = library::tag("Beach  reads");
    let shelf = change(json!({ "tag:space": "", own: name, "series": "Mine" }));
    let book = &shelf.books[0];
    assert!(book.is_on("tag:beach-reads") && !book.is_on("tag:space"));
    assert_eq!((book.series.as_str(), book.volume), ("Mine", 0));

    let shelf = change(json!({ "series": null, "volume": 2, "year": 1964, "pages": 9 }));
    let book = &shelf.books[0];
    assert_eq!((book.series.as_str(), book.volume), ("Dune Saga", 2));
    assert_eq!((book.year, book.pages), (1964, 9));
    assert_eq!(shelf.label(Kind::Tag, "beach-reads"), "Beach reads");

    let filter = |places: &[&str]| places.iter().map(|it| (*it).into()).collect();
    assert!(matches(
        book,
        &filter(&["rating:4", "rating:5", "language:en"])
    ));
    assert!(!matches(book, &filter(&["rating:5", "language:de"])));
}

#[test]
fn turns_the_order_around_and_keeps_missing_values_last() {
    let (_folder, mut library) = new_library();
    let books = [
        ("Short", 90),
        ("Long", 700),
        ("Unknown", 0),
        ("Middle", 250),
    ];
    for (number, (title, pages)) in books.into_iter().enumerate() {
        let item = format!("book:{number}");
        set(
            &mut library,
            &item,
            json!({ "title": title, "pages": pages }),
        );
    }
    let sorted = |is_reversed| {
        let order = Order::Pages;
        let shelf = library.shelf(Sort { order, is_reversed }).unwrap();
        let books = shelf.books.iter().map(|book| book.title.clone());
        books.collect::<Vec<_>>()
    };
    assert_eq!(sorted(false), ["Long", "Middle", "Short", "Unknown"]);
    assert_eq!(sorted(true), ["Short", "Middle", "Long", "Unknown"]);

    let shelf = library.shelf(Order::Title).unwrap();
    let long = shelf.books.iter().find(|it| it.is_on("length:500"));
    assert_eq!(long.unwrap().title, "Long");
}

#[test]
fn keeps_views_and_takes_changes_back() {
    let (_folder, mut library) = new_library();
    let view = |name: &str| View {
        name: name.into(),
        place: "shelf:Read".into(),
        query: "whale".into(),
        filter: ["rating:5".to_owned()].into(),
    };
    let names = |library: &Library| {
        let views = library.views().unwrap().into_iter();
        views.map(|view| view.name).collect::<Vec<_>>()
    };
    library.change_view(None, Some(&view("Whales"))).unwrap();
    assert_eq!(library.views().unwrap(), [view("Whales")]);

    // Another device can write anything.
    set(&mut library, "view:odd", json!({ "name": 3 }));
    set(&mut library, "view:empty", json!({ "query": "x" }));
    assert_eq!(names(&library), ["Whales"]);

    let old = view("Whales");
    library
        .change_view(Some(&old), Some(&view("WHALES")))
        .unwrap();
    assert_eq!(names(&library), ["WHALES"]);
    library.change_view(Some(&old), Some(&view("Sea"))).unwrap();
    assert_eq!(names(&library), ["Sea"]);
    library.change_view(Some(&view("Sea")), None).unwrap();
    assert!(names(&library).is_empty());
    library.undo().unwrap();
    assert_eq!(names(&library), ["Sea"]);
}

#[test]
fn replaces_a_file_that_is_being_read() {
    let folder = TempDir::new().unwrap();
    let path = write(&folder, "settings.json", "old");
    let mut reader = fs::File::open(&path).unwrap();
    replace_file(&path, b"new").unwrap();

    assert_eq!(fs::read(&path).unwrap(), b"new");
    assert_eq!(std::io::read_to_string(&mut reader).unwrap(), "old");
    assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
}

#[test]
fn collects_and_exports_notes() {
    let (_folder, mut library) = new_library();
    let books = json!({ "title": "Walden", "author": "Thoreau", "review": "Slow." });
    set(&mut library, "book:1", books);
    set(
        &mut library,
        "book:2",
        json!({ "title": "Émile", "same": null }),
    );
    set(
        &mut library,
        "book:3",
        json!({ "title": "Emile", "same": "book:2" }),
    );
    set(
        &mut library,
        "book:4",
        json!({ "title": "Gone", "removed": true }),
    );
    let mark = |book: &str, text: &str, part: f64| {
        json!({
            "book": book, "text": text, "color": "Blue", "chapter": "Economy",
            "start": { "offset": 1, "quote": "x", "part": part },
        })
    };
    set(&mut library, "highlight:a", mark("book:1", "later", 0.5));
    let mut first = mark("book:1", "two\nlines", 0.126);
    first["note"] = "Mine".into();
    set(&mut library, "highlight:b", first);
    set(&mut library, "highlight:c", mark("book:3", "merged", 0.0));
    set(
        &mut library,
        "highlight:d",
        mark("book:4", "of a removed book", 0.0),
    );
    let mut removed = mark("book:1", "removed", 0.0);
    removed["removed"] = true.into();
    set(&mut library, "highlight:e", removed);
    let position = json!({ "page": 3, "pages": 10 });
    let bookmark = json!({ "book": "book:1", "position": position, "excerpt": "here" });
    set(&mut library, "bookmark:f", bookmark);

    let notes = library.notes("").unwrap();
    let texts: Vec<_> = notes.iter().map(|it| it.text.as_str()).collect();
    assert_eq!(texts, ["merged", "", "two\nlines", "here", "later"]);
    assert_eq!(notes[0].book, "book:2");
    let found = library.notes("ECONOMY mine").unwrap();
    assert_eq!(found, [notes[2].clone()]);
    assert_eq!(
        markdown(&notes[1..]),
        "# Walden\n\nThoreau\n\nSlow.\n\n## Economy\n\n> two\n> lines (13 %)\n\nMine\n\
         \n- here (30 %)\n\n> later (50 %)\n"
    );
}

#[test]
fn counts_what_was_read() {
    let (_folder, mut library) = new_library();
    let time = |day: &str| {
        let day = day.parse::<Date>().unwrap().at(12, 0, 0, 0);
        let zone = TimeZone::system();
        json!(zone.to_timestamp(day).unwrap().as_millisecond())
    };
    let read = |started: &str, finished: &str| {
        json!({ "title": "Read", "author": "Ende", "shelf": "Read", "rating": 4,
            "tag:fantasy": "Fantasy",
            "started": time(started), "finished": time(finished) })
    };
    let mut twice = read("2026-03-05", "2026-03-10");
    let earlier = time("2026-03-05").to_string();
    twice[format!("read:{earlier}")] = time("2025-12-30");
    twice["rating"] = 5.into();
    set(&mut library, "work:1", twice);
    set(&mut library, "work:2", read("2026-02-27", "2026-03-01"));
    let undated = json!({ "title": "Read", "shelf": "Read" });
    set(&mut library, "work:3", undated);
    let now =
        json!({ "title": "Now", "shelf": "Reading", "started": time("2026-04-01") });
    set(&mut library, "work:4", now);

    let pages = [
        ("2026-03-01", 30),
        ("2026-03-02", 9),
        ("2025-12-31", 5),
        ("x", 1),
    ];
    let pages = pages.map(|(day, pages)| (day.into(), pages)).into();
    let shelf = library.shelf(Order::Added).unwrap();
    let goals = [("", 12), ("tag:fantasy", 4), (PAGES_A_DAY, 20)];
    let goals = goals.map(|(place, amount)| (place.into(), amount)).into();
    let today = "2026-03-02".parse().unwrap();
    let of = |year| Statistics::new(&shelf, &pages, year, &goals, today);

    let year = of(Some(2026));
    assert_eq!(year.years, [2026, 2025]);
    assert_eq!((year.pages, year.books.len()), (39, 2));
    // The 1st, 2nd, 5th and 10th of March.
    assert_eq!((year.reading_days, year.rating), (4, Some(4.5)));
    assert_eq!(year.best(&shelf)[0].item, "work:1");
    let march = &year.parts[2];
    assert_eq!((march.pages, march.finished, march.open), (39, 2, 2));
    assert_eq!(year.days.len(), 365);
    let march_5 = &year.days[31 + 28 + 4];
    assert_eq!(march_5.open, 1, "both readings are of the same book");
    let goals = year.goals.iter().map(|it| (it.done, it.ahead, it.reached));
    assert_eq!(goals.collect::<Vec<_>>(), [(2, 0, 0), (9, 0, 1), (2, 2, 0)]);

    let all = of(None);
    assert_eq!((all.pages, all.books.len(), all.reading_days), (44, 3, 5));
    assert_eq!(all.parts.len(), 2);
    assert!(all.days.is_empty());

    // Every figure leads to as many books as it says.
    let count = |place: String| {
        let books = shelf.books.iter();
        books.filter(|book| book.is_on(&place)).count()
    };
    for part in year.parts.iter().chain(&all.parts) {
        assert_eq!(count(Kind::Finished.place(&part.value)), part.finished);
        assert_eq!(count(Kind::Reading.place(&part.value)), part.open);
    }
    for day in &year.days {
        assert_eq!(count(Kind::Reading.place(&day.date.to_string())), day.open);
    }
    for wrong in ["", "2026-13", "2026-02-30", "2026-12-271"] {
        assert_eq!(count(Kind::Finished.place(wrong)), 0);
    }
}

/// Looks until nothing can be added any more.
fn look(library: &mut Library, folder: &Path, watch: &mut Watch) -> usize {
    let (mut added, mut now) = (0, Instant::now());
    loop {
        let folders = [folder.into()];
        let looked = library.look(&folders, watch, now, &nothing).unwrap();
        now += SETTLED;
        added += looked.added;
        if !looked.is_waiting {
            return added;
        }
    }
}

const STORY: &str = "<FictionBook><description><title-info><book-title>Momo\
    </book-title></title-info></description><body><section><p>Once</p></section></body>\
    </FictionBook>";

#[test]
fn a_watched_folder_gives_each_book_once() {
    let (folder, mut library) = new_library();
    let watched = folder.path().join("watched");
    let mut watch = Watch::default();
    let mut look = |library: &mut Library| look(library, &watched, &mut watch);
    assert_eq!(look(&mut library), 0, "the folder is not there yet");

    let file = write(&folder, "watched/new/momo.fb2", STORY);
    write(&folder, "watched/notes.txt", "no book");
    write(&folder, "watched/.Trash-1000/old.fb2", STORY);
    assert_eq!(look(&mut library), 1);
    assert_eq!(titles(&library, ""), ["Momo"]);
    assert!(!library.undo().unwrap(), "the user did not do it");
    assert_eq!(look(&mut library), 0);

    // Removed, then the disk is away for a while and the file has another name.
    let book = library.shelf(Order::Added).unwrap().books[0].item.clone();
    set(&mut library, &book, json!({ "removed": true }));
    let away = folder.path().join("away");
    fs::rename(&watched, &away).unwrap();
    assert_eq!(look(&mut library), 0);
    fs::rename(&away, &watched).unwrap();
    fs::rename(&file, watched.join("renamed.fb2")).unwrap();
    assert_eq!(look(&mut library), 0);
    assert_eq!(titles(&library, ""), [""; 0]);

    // By hand it can come back.
    add(&mut library, &watched.join("renamed.fb2"));
    assert_eq!(titles(&library, ""), ["Momo"]);
}

#[test]
fn a_watched_folder_waits_until_a_file_is_complete() {
    let (folder, mut library) = new_library();
    let watched = [folder.path().join("watched")];
    let mut watch = Watch::default();
    let mut now = Instant::now();
    let mut look_after = |wait| {
        now += wait;
        library.look(&watched, &mut watch, now, &nothing).unwrap()
    };
    for end in [30, 60, STORY.len()] {
        write(&folder, "watched/momo.fb2", &STORY[..end]);
        let looked = look_after(SETTLED);
        assert!(looked.added == 0 && looked.is_waiting);
    }
    let soon = look_after(SETTLED / 2);
    assert!(soon.added == 0 && soon.is_waiting);
    assert_eq!(look_after(SETTLED / 2).added, 1);

    let mut look = || look_after(SETTLED);

    // One that stopped halfway is tried again as soon as it goes on.
    let path = write(&folder, "watched/emma.fb2", "PK half");
    write(&folder, "watched/empty.fb2", "");
    look();
    assert_eq!(look().unreadable, std::slice::from_ref(&path));
    let looked = look();
    assert!(!looked.is_waiting && looked.unreadable == std::slice::from_ref(&path));
    fs::write(&path, STORY.replace("Momo", "Emma")).unwrap();
    assert!(look().is_waiting);
    assert_eq!(look().added, 1);
}

fn backup_folder(folder: &TempDir) -> PathBuf {
    let backups = folder.path().join("backups");
    fs::create_dir_all(&backups).unwrap();
    backups
}

fn restore(library: &mut Library, backup: &Path, folder: &Path) -> anyhow::Result<()> {
    let copy = library.read_backup(backup)?;
    library.restore(copy, folder)
}

#[test]
fn a_backup_brings_everything_back_and_keeps_what_was_there() {
    let (folder, mut library) = new_library();
    let backups = backup_folder(&folder);
    let picture = sha256(b"picture");
    write(&folder, &format!("library.covers/{picture}"), "picture");
    let watched = write(&folder, "watched/momo.fb2", STORY);
    let watched = watched.parent().unwrap();
    set(
        &mut library,
        "work:1",
        json!({ "title": "One", "rating": 5 }),
    );
    library.back_up(&backups).unwrap();
    let before = library.export_json().unwrap();

    set(&mut library, "work:1", json!({ "rating": 1 }));
    set(&mut library, "work:2", json!({ "title": "Two" }));
    assert_eq!(look(&mut library, watched, &mut Watch::default()), 1);
    let after = library.export_json().unwrap();
    fs::remove_dir_all(library.picture_folder()).unwrap();

    let first = library.backups(&backups).unwrap().remove(0);
    restore(&mut library, &first.path, &backups).unwrap();
    assert_eq!(library.export_json().unwrap(), before);
    assert!(
        !library.undo().unwrap(),
        "the steps belong to what was there"
    );
    assert!(library.picture_folder().join(&picture).exists());
    assert_eq!(look(&mut library, watched, &mut Watch::default()), 1);

    let made = library.backups(&backups).unwrap();
    assert_eq!((made.len(), &made[1]), (2, &first));
    restore(&mut library, &made[0].path, &backups).unwrap();
    assert_eq!(library.export_json().unwrap(), after);
    let backups = fs::read_dir(backups).unwrap().flatten();
    for file in backups.map(|entry| entry.path()).filter(|it| it.is_file()) {
        let name = file.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.starts_with("Shelf "), "left behind: {name}");
    }
}

#[test]
fn misses_files_that_were_added_after_a_restore() {
    let (folder, mut library) = new_library();
    let backups = backup_folder(&folder);
    // Each file is added under another name of this device.
    for name in ["one.txt", "two.txt", "three.txt"] {
        let path = write(&folder, name, name);
        add(&mut library, &path);
        library.back_up(&backups).unwrap();
        let last = library.backups(&backups).unwrap().remove(0).path;
        restore(&mut library, &last, &backups).unwrap();
    }
    drop(library);
    // Without the index, only the store knows who added them.
    fs::remove_file(folder.path().join("library.files")).unwrap();
    fs::remove_dir_all(folder.path().join("books")).unwrap();

    let library = open(&folder);
    let checked = library.check().unwrap();
    assert_eq!(checked.len(), 3);
    for (book, state) in checked {
        assert!(
            matches!(state, FileState::Bad(_)),
            "{}: {state:?}",
            book.title
        );
    }
}

#[test]
fn a_backup_is_complete_while_the_library_changes() {
    let (folder, library) = new_library();
    let backups = backup_folder(&folder);
    let mut writer = open(&folder);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            for number in 0..200 {
                // Both fields are one change.
                let fields = json!({ "title": "t", "rating": number, "page": number });
                set(&mut writer, "work:1", fields);
            }
        });
        for _ in 0..5 {
            library.back_up(&backups).unwrap();
        }
    });
    for backup in library.backups(&backups).unwrap() {
        let copy = library.read_backup(&backup.path).unwrap();
        let store = Store::open(&copy, "desk").unwrap();
        let book = store.item("work:1").unwrap();
        assert_eq!(book.get("rating"), book.get("page"));
    }
}

#[test]
fn a_damaged_backup_changes_nothing() {
    let (folder, mut library) = new_library();
    let backups = backup_folder(&folder);
    for number in 0..500 {
        let title = format!("{number} {}", "long ".repeat(20));
        set(
            &mut library,
            &format!("work:{number}"),
            json!({ "title": title }),
        );
    }
    library.back_up(&backups).unwrap();
    let good = library.backups(&backups).unwrap().remove(0).path;
    let bytes = fs::read(&good).unwrap();
    let before = library.export_json().unwrap();

    let mut spoiled = bytes.clone();
    let middle = bytes.len() / 2;
    spoiled[middle..middle + 9000].fill(7);
    let other = folder.path().join("other.db");
    Connection::open(&other)
        .and_then(|it| it.execute_batch("CREATE TABLE books (title TEXT)"))
        .unwrap();
    let other = fs::read(other).unwrap();
    for bad in [&spoiled, &bytes[..middle], b"", b"no database", &other] {
        fs::write(&good, bad).unwrap();
        assert!(restore(&mut library, &good, &backups).is_err());
        assert_eq!(library.export_json().unwrap(), before);
        set(&mut library, "work:1", json!({ "rating": bad.len() }));
        library.undo().unwrap();
    }

    // Without a place for what is there now, it is not replaced either.
    fs::write(&good, bytes).unwrap();
    set(&mut library, "work:1", json!({ "title": "New" }));
    assert!(restore(&mut library, &good, &folder.path().join("gone")).is_err());
    assert_eq!(field(&library, "work:1", "title"), "New");
}

#[test]
fn keeps_the_last_ten_backups_and_one_of_each_month_before() {
    let (folder, library) = new_library();
    let backups = backup_folder(&folder);
    let name = |day: &str, device: &str| format!("Shelf {day} 10-00-00 {device}.db");
    let months = ["2020-01-05", "2020-01-20", "2020-02-01", "2020-02-02"];
    let days = (1..=9).map(|day| format!("2020-03-0{day}"));
    for day in months.map(String::from).into_iter().chain(days) {
        fs::write(backups.join(name(&day, "desk")), "").unwrap();
    }
    fs::write(backups.join(name("2020-01-01", "other")), "").unwrap();
    fs::write(backups.join("My 2020-01-01.db"), "").unwrap();

    library.back_up(&backups).unwrap();

    let left = library.backups(&backups).unwrap();
    let mine = left.iter().filter(|it| it.is_own);
    let days: Vec<_> = mine.map(|it| it.time.date().to_string()).collect();
    assert_eq!(days.len(), 12);
    assert_eq!(days[10..], ["2020-02-02", "2020-01-20"]);
    assert_eq!(left.len(), 13, "those of other computers stay");
    assert!(backups.join("My 2020-01-01.db").exists());
}

fn twins(library: &Library) -> Vec<Vec<String>> {
    let shelf = library.shelf(Order::Added).unwrap();
    let mut twins = BTreeMap::<_, Vec<_>>::new();
    for book in shelf.books.into_iter().filter(|book| book.twin > 0) {
        twins.entry(book.twin).or_default().push(book.item);
    }
    let mut twins: Vec<_> = twins.into_values().collect();
    twins.iter_mut().for_each(|it| it.sort());
    twins.sort();
    twins
}

#[test]
fn finds_books_that_are_there_twice() {
    let (_folder, mut library) = new_library();
    let books = [
        (
            "book:1",
            json!({ "title": "Momo", "author": "Ende, Michael" }),
        ),
        (
            "work:1",
            json!({ "title": "MOMO!", "author": "Michael Ende" }),
        ),
        (
            "work:2",
            json!({ "title": "Momo", "author": "Jonas Weber" }),
        ),
        (
            "work:3",
            json!({ "title": "Dune (Dune, #1)", "isbn": "0441172717" }),
        ),
        (
            "work:4",
            json!({ "title": "Der Wüstenplanet", "isbn": "9780441172719" }),
        ),
        (
            "work:5",
            json!({ "title": "Dune", "volume": 1, "series": "Dune" }),
        ),
        (
            "work:6",
            json!({ "title": "Saga", "volume": 1, "series": "Saga" }),
        ),
        (
            "work:7",
            json!({ "title": "Saga", "volume": 2, "series": "Saga" }),
        ),
        ("work:8", json!({ "title": "Emma", "language": "en" })),
        ("work:9", json!({ "title": "Emma", "language": "de" })),
        ("book:5", json!({ "title": "One", "file": "ab" })),
        ("book:6", json!({ "title": "Two", "file": "ab" })),
        ("book:7", json!({ "title": "???" })),
        ("book:8", json!({ "title": "!!!" })),
    ];
    for (item, fields) in books {
        set(&mut library, item, fields);
    }
    let expected = [
        vec!["book:1", "work:1"],
        vec!["book:5", "book:6"],
        vec!["work:3", "work:4", "work:5"],
    ];
    assert_eq!(twins(&library), expected);

    library.merge(&["book:1".into()], "work:1").unwrap();
    set(&mut library, "book:5", json!({ "removed": true }));
    assert_eq!(twins(&library), expected[2..]);
}

#[test]
fn merging_loses_nothing_and_is_one_step() {
    let (_folder, mut library) = new_library();
    let day = 24 * 60 * 60 * 1000;
    let kept = json!({
        "title": "Momo", "added": 9, "shelf": "Read", "started": day, "notes": "mine",
        "finished": 2 * day, "file": "ab", "fileType": "epub", "rating": 4,
        "list:a": "A", "coverUrl": "https://shlf.bid/a", "lentTo": "Kim", "lentOn": 9,
    });
    let second = json!({
        "title": "Momo!", "added": 5, "shelf": "Read", "started": 5 * day,
        "finished": 7 * day, "file": "cd", "fileType": "pdf", "position": { "page": 3 },
        "notes": "yours", "list:b": "B", "lentTo": "Ada", "lentOn": 8, "cover": "ef",
        "rating": 2, "review": "good", "dismissed": true,
    });
    let third = json!({ "title": "Momo", "notes": "min", "shelf": "Want", "isbn": "1",
        "lentTo": "Kim" });
    let books = [("work:1", &kept), ("book:2", &second), ("book:3", &third)];
    for (item, fields) in books {
        set(&mut library, item, fields.clone());
    }
    set(&mut library, "highlight:a", json!({ "book": "book:2" }));

    let others = ["book:2".to_owned(), "book:3".to_owned()];
    library.merge(&others, "work:1").unwrap();

    let mut expected = kept.clone();
    let taken = json!({
        "added": 5, "notes": "mine\n\nyours", "list:b": "B", "lentTo": "Kim, Ada",
        "lentOn": 8, "review": "good", "isbn": "1",
        format!("read:{}", 7 * day): 5 * day,
    });
    let expected_fields = expected.as_object_mut().unwrap();
    expected_fields.extend(taken.as_object().unwrap().clone());
    let merged = Value::from(library.store.item("work:1").unwrap());
    assert_eq!(merged, expected);
    assert_eq!(titles(&library, ""), ["Momo"]);
    assert_eq!(library.marks("highlight", "work:1").unwrap().len(), 1);
    assert_eq!(library.current("book:2").unwrap(), "work:1");
    let notes = library.notes("").unwrap().into_iter().map(|it| it.note);
    let mut notes: Vec<_> = notes.filter(|it| !it.is_empty()).collect();
    notes.sort();
    assert_eq!(notes, ["good", "mine\n\nyours"]);

    let files = library.other_files("work:1").unwrap();
    assert_eq!(files, [("book:2".to_owned(), "pdf".to_owned())]);
    let of_file = |library: &Library, item| {
        let book = library.store.item(item).unwrap();
        ["file", "fileType", "position"].map(|name| book.get(name).cloned())
    };
    let epub = [Some(json!("ab")), Some(json!("epub")), None];
    let page = json!({ "page": 3 });
    let pdf = [Some(json!("cd")), Some(json!("pdf")), Some(page)];
    for (own, other) in [(&pdf, &epub), (&epub, &pdf)] {
        library.swap_files("work:1", "book:2").unwrap();
        assert_eq!(of_file(&library, "work:1"), *own);
        assert_eq!(of_file(&library, "book:2"), *other);
    }

    library.undo().unwrap();
    library.undo().unwrap();
    library.undo().unwrap();
    for (item, fields) in books {
        assert_eq!(&Value::from(library.store.item(item).unwrap()), fields);
    }
    assert_eq!(titles(&library, "").len(), 3);
}

#[test]
fn a_wanted_book_takes_how_far_the_other_was_read() {
    let (_folder, mut library) = new_library();
    set(
        &mut library,
        "work:1",
        json!({ "title": "Momo", "shelf": "Want" }),
    );
    let read = json!({ "title": "Momo", "shelf": "Read", "started": 5, "finished": 9 });
    set(&mut library, "book:2", read.clone());
    library.merge(&["book:2".into()], "work:1").unwrap();
    assert_eq!(Value::from(library.store.item("work:1").unwrap()), read);
}

#[test]
fn a_position_stays_with_its_file() {
    let read = |file: &str, page: i64| {
        json!({ "title": "Momo", "file": file, "fileType": "pdf",
            "position": { "page": page } })
    };
    let wanted = json!({ "title": "Momo", "position": { "page": 1 } });
    let unread = json!({ "title": "Momo", "file": "ab", "fileType": "pdf" });
    let cases = [
        (wanted, read("ab", 7), "ab", 7),
        (unread, read("ab", 7), "ab", 7),
        (read("ab", 2), read("ab", 7), "ab", 2),
        (read("ab", 2), read("cd", 7), "ab", 2),
    ];
    for (known, other, file, page) in cases {
        let (_folder, mut library) = new_library();
        set(&mut library, "work:1", known);
        set(&mut library, "book:2", other);
        library.merge(&["book:2".into()], "work:1").unwrap();
        assert_eq!(field(&library, "work:1", "file"), file);
        assert_eq!(field(&library, "work:1", "position")["page"], page);
    }
}

#[test]
fn says_which_books_need_care_and_which_were_removed() {
    let (folder, mut library) = new_library();
    set(
        &mut library,
        "work:1",
        json!({ "title": "One", "author": "A", "file": "ab" }),
    );
    assert!(!library.shelf(Order::Added).unwrap().needs_care());

    let bare = add(&mut library, &write(&folder, "in/Bare.txt", "text"));
    set(
        &mut library,
        "work:2",
        json!({ "title": "Two", "author": "B" }),
    );
    set(
        &mut library,
        "work:2",
        json!({ "lentTo": "Kim", "lentOn": 7 }),
    );
    set(
        &mut library,
        "work:3",
        json!({ "title": "Gone", "removed": true }),
    );
    let shelf = library.shelf(Order::Added).unwrap();
    let care = shelf.care().into_iter();
    let care: Vec<_> = care.map(|it| (it.value, it.count)).collect();
    let expected = [
        ("lent", 1),
        ("unknown", 1),
        ("author", 1),
        ("cover", 1),
        ("file", 1),
        ("removed", 1),
    ];
    assert_eq!(care, expected.map(|(name, count)| (name.into(), count)));
    let of_bare = shelf.books.iter().find(|book| book.item == bare).unwrap();
    assert!(of_bare.is_on("care:cover") && !of_bare.is_on("care:file"));

    drop(library);
    let library = open(&folder);
    let removed = library.removed_books(Order::Added).unwrap();
    assert_eq!(removed.books.len(), 1);
    assert_eq!(removed.books[0].title, "Gone");
}

#[test]
fn recognises_a_corrected_book_later() {
    let (folder, mut library) = new_library();
    let item = add(&mut library, &write(&folder, "in/Mono.txt", "text"));
    set(
        &mut library,
        &item,
        json!({ "title": "Momo", "notes": "n" }),
    );
    let find = |_: &str, title: &str, _: &str| {
        found(7, title, "Michael Ende").filter(|_| title == "Momo")
    };
    let items = [item.clone(), "work:9".into()];
    assert_eq!(library.recognise(&items, &nothing).unwrap(), 0);
    assert_eq!(library.recognise(&items, &find).unwrap(), 1);
    assert_eq!(library.current(&item).unwrap(), "work:7");
    assert_eq!(field(&library, "work:7", "author"), "Michael Ende");
    assert_eq!(field(&library, "work:7", "notes"), "n");
    assert!(library.file("work:7").unwrap().is_some());

    library.undo().unwrap();
    let shelf = library.shelf(Order::Added).unwrap();
    assert_eq!(shelf.books.len(), 1);
    assert_eq!(shelf.books[0].item, item);
}

#[test]
fn a_watched_folder_knows_merged_and_removed_books() {
    let (folder, mut library) = new_library();
    let other = STORY.replace("Once", "Twice");
    let kept = add(&mut library, &write(&folder, "in/momo.fb2", STORY));
    let merged = add(&mut library, &write(&folder, "in/other.fb2", &other));
    library.merge(std::slice::from_ref(&merged), &kept).unwrap();
    let before = library.export_json().unwrap();

    let watched = folder.path().join("watched");
    let mut watch = Watch::default();
    write(&folder, "watched/copy.fb2", &other);
    assert_eq!(look(&mut library, &watched, &mut watch), 0);
    assert_eq!(library.export_json().unwrap(), before);
    assert!(
        library.undo().unwrap(),
        "the merging is still the last step"
    );
    assert_eq!(titles(&library, "").len(), 2);

    library.merge(&[merged], &kept).unwrap();
    set(&mut library, &kept, json!({ "removed": true }));
    write(&folder, "watched/again.fb2", STORY);
    write(&folder, "watched/other.fb2", &other);
    assert_eq!(look(&mut library, &watched, &mut watch), 0);
    assert_eq!(titles(&library, ""), [""; 0]);
    let removed = library.removed_books(Order::Added).unwrap();
    assert_eq!(removed.books.len(), 1);
}

#[test]
fn a_backup_has_merged_and_removed_books() {
    let (folder, mut library) = new_library();
    let backups = backup_folder(&folder);
    let gone = json!({ "title": "Gone", "removed": true });
    set(&mut library, "work:3", gone);
    for (item, file) in [("work:1", "ab"), ("work:2", "cd")] {
        let book = json!({ "title": "Momo", "file": file, "fileType": "epub" });
        set(&mut library, item, book);
    }
    library.merge(&["work:2".into()], "work:1").unwrap();
    library.back_up(&backups).unwrap();
    library.undo().unwrap();
    library.note_cover("work:1", false).unwrap();
    assert_eq!(titles(&library, ""), ["Momo", "Momo"]);

    let backup = library.backups(&backups).unwrap().remove(0);
    restore(&mut library, &backup.path, &backups).unwrap();
    let shelf = library.shelf(Order::Added).unwrap();
    assert_eq!((shelf.books.len(), shelf.removed), (1, 1));
    assert!(shelf.books[0].has_cover, "it can have had another file");
    library.swap_files("work:1", "work:2").unwrap();
    assert_eq!(field(&library, "work:1", "file"), "cd");
}
