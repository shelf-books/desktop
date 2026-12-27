// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use std::sync::LazyLock;

pub struct Texts {
    pub search: &'static str,
    pub covers: &'static str,
    pub table: &'static str,
    pub add_books: &'static str,
    pub adding: &'static str,
    pub not_added: &'static str,
    pub failed: &'static str,
    pub nothing: &'static str,
    pub books: &'static str,
    pub all_books: &'static str,
    pub lists: &'static str,
    pub title: &'static str,
    pub author: &'static str,
    pub shelf: &'static str,
    pub added: &'static str,
    pub reading: &'static str,
    pub want: &'static str,
    pub read: &'static str,
    pub abandoned: &'static str,
    pub rating: &'static str,
    pub started: &'static str,
    pub finished: &'static str,
    pub add_date: &'static str,
    pub date_format: &'static str,
    pub wrong_date: &'static str,
    pub notes: &'static str,
    pub add_notes: &'static str,
    pub review: &'static str,
    pub add_list: &'static str,
    pub leave_list: &'static str,
    pub more: &'static str,
    pub remove: &'static str,
    pub removed: &'static str,
    pub undo: &'static str,
    pub close: &'static str,
}

const ENGLISH: Texts = Texts {
    search: "Search",
    covers: "Covers",
    table: "Table",
    add_books: "Add books",
    adding: "Adding books",
    not_added: "Could not be read",
    failed: "That did not work",
    nothing: "No books here",
    books: "Books",
    all_books: "All books",
    lists: "Lists",
    title: "Title",
    author: "Author",
    shelf: "Shelf",
    added: "Added",
    reading: "Reading",
    want: "Want to read",
    read: "Read",
    abandoned: "Abandoned",
    rating: "Rating",
    started: "Started",
    finished: "Finished",
    add_date: "Add date",
    date_format: "%-d %b %Y",
    wrong_date: "Write dates like this",
    notes: "Notes",
    add_notes: "Add notes",
    review: "Review",
    add_list: "Add to a list",
    leave_list: "Take off the list",
    more: "More",
    remove: "Remove",
    removed: "Removed",
    undo: "Undo",
    close: "Close",
};

const GERMAN: Texts = Texts {
    search: "Suchen",
    covers: "Cover",
    table: "Tabelle",
    add_books: "Bücher hinzufügen",
    adding: "Bücher werden hinzugefügt",
    not_added: "Nicht lesbar",
    failed: "Das hat nicht geklappt",
    nothing: "Hier sind keine Bücher",
    books: "Bücher",
    all_books: "Alle Bücher",
    lists: "Listen",
    title: "Titel",
    author: "Autor",
    shelf: "Regal",
    added: "Hinzugefügt",
    reading: "Lese ich",
    want: "Will ich lesen",
    read: "Gelesen",
    abandoned: "Abgebrochen",
    rating: "Bewertung",
    started: "Begonnen",
    finished: "Beendet",
    add_date: "Datum hinzufügen",
    date_format: "%-d.%-m.%Y",
    wrong_date: "Schreibe ein Datum so",
    notes: "Notizen",
    add_notes: "Notizen hinzufügen",
    review: "Rezension",
    add_list: "Zu einer Liste hinzufügen",
    leave_list: "Von der Liste nehmen",
    more: "Mehr",
    remove: "Entfernen",
    removed: "Entfernt",
    undo: "Rückgängig",
    close: "Schließen",
};

/// In the language of the system.
pub static TEXTS: LazyLock<Texts> = LazyLock::new(|| {
    let locale = sys_locale::get_locale().unwrap_or_default();
    match locale.starts_with("de") {
        true => GERMAN,
        false => ENGLISH,
    }
});

impl Texts {
    /// How the library calls each shelf, its name and its icon.
    pub fn shelves(&self) -> [(&'static str, &'static str, &'static [u8]); 4] {
        [
            ("Reading", self.reading, icon!("book-open")),
            ("Want", self.want, icon!("bookmark")),
            ("Read", self.read, icon!("circle-check")),
            ("Abandoned", self.abandoned, icon!("circle-x")),
        ]
    }
}
