// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

//! What the user marked and wrote in all books.

use crate::{Fields, Library, follow, into_text, is_book, plain};
use anyhow::Result;
use serde_json::Value;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NoteKind {
    /// About the whole book, such as a review.
    Book,
    Highlight,
    Bookmark,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub kind: NoteKind,
    /// The item of its book.
    pub book: String,
    pub title: String,
    pub author: String,
    pub chapter: String,
    /// From the book.
    pub text: String,
    /// What the user wrote.
    pub note: String,
    /// Only a highlight has one.
    pub color: String,
    /// Null for the whole book.
    pub position: Value,
}

impl Note {
    /// How much of the book is before it, from 0 to 1.
    fn part(&self) -> Option<f64> {
        let number = |name: &str| self.position[name].as_f64();
        let pages = || Some(number("page")? / number("pages")?.max(1.0));
        number("part").or_else(pages)
    }

    /// Such as `43 %`.
    pub fn percent(&self) -> Option<String> {
        let part = self.part()?.clamp(0.0, 1.0);
        Some(format!("{:.0} %", part * 100.0))
    }

    fn has_words(&self, words: &str) -> bool {
        let parts = [
            &self.title,
            &self.author,
            &self.chapter,
            &self.text,
            &self.note,
        ];
        let parts = parts.map(|part| plain(part)).join("\n");
        words.split_whitespace().all(|word| parts.contains(word))
    }
}

impl Library {
    /// Those that have all words of `query`, in the order of the books.
    pub fn notes(&self, query: &str) -> Result<Vec<Note>> {
        let (same, removed) = (self.same()?, self.removed()?);
        let mut found = Vec::new();
        for field in ["notes", "review"] {
            let texts = self.texts(field)?;
            for (book, note) in &texts {
                let whole = follow(&same, book);
                let of_whole = texts.get(whole).filter(|_| whole != book);
                // Merging already gave it to the book that stayed.
                let is_double = of_whole.is_some_and(|it| it.contains(note.as_str()));
                if is_book(book) && !note.trim().is_empty() && !is_double {
                    let note = note.as_str().into();
                    let fields = Fields::from_iter([("note".into(), note)]);
                    found.push((NoteKind::Book, book.clone(), fields));
                }
            }
        }
        for (item, book) in self.texts("book")? {
            let kind = match item.split(':').next() {
                Some("highlight") => NoteKind::Highlight,
                Some("bookmark") => NoteKind::Bookmark,
                _ => continue,
            };
            if !removed.contains(&item) {
                found.push((kind, book, self.store.item(&item)?));
            }
        }

        let (titles, authors) = (self.texts("title")?, self.texts("author")?);
        let words = plain(query);
        let notes = found.into_iter().map(|(kind, book, mut fields)| {
            let book = follow(&same, &book).to_owned();
            let of_book = |texts: &HashMap<_, String>| texts.get(&book).cloned();
            let title = of_book(&titles).unwrap_or_default();
            let author = of_book(&authors).unwrap_or_default();
            let mut get = |name: &str| fields.remove(name).unwrap_or_default();
            let (text, position) = match kind {
                NoteKind::Bookmark => ("excerpt", "position"),
                _ => ("text", "start"),
            };
            Note {
                kind,
                title,
                author,
                chapter: into_text(get("chapter")),
                text: into_text(get(text)),
                note: into_text(get("note")),
                color: into_text(get("color")),
                position: get(position),
                book,
            }
        });
        let is_found = |it: &Note| !removed.contains(&it.book) && it.has_words(&words);
        let mut notes: Vec<_> = notes.filter(is_found).collect();
        notes.sort_by_cached_key(|note| {
            let part = note.part().map(|part| (part * 1e9) as i64);
            (plain(&note.title), note.book.clone(), part)
        });
        Ok(notes)
    }
}

/// For other programs, such as Obsidian. The notes of a book have to be in a row.
pub fn markdown(notes: &[Note]) -> String {
    let mut text = String::new();
    let (mut book, mut chapter) = ("", "");
    for note in notes {
        if book != note.book {
            let gap = if book.is_empty() { "" } else { "\n" };
            (book, chapter) = (&note.book, "");
            text += &format!("{gap}# {}\n\n{}\n", note.title, note.author);
        }
        if chapter != note.chapter && !note.chapter.is_empty() {
            chapter = &note.chapter;
            text += &format!("\n## {}\n", note.chapter);
        }

        let place = note.percent().map(|percent| format!(" ({percent})"));
        let place = place.unwrap_or_default();
        text += "\n";
        match note.kind {
            NoteKind::Book => {}
            NoteKind::Bookmark => text += &format!("- {}{place}\n", note.text),
            NoteKind::Highlight => {
                let lines: Vec<_> = note.text.lines().collect();
                text += &format!("> {}{place}\n", lines.join("\n> "));
            }
        }
        if !note.note.is_empty() {
            let gap = if note.kind == NoteKind::Book {
                ""
            } else {
                "\n"
            };
            text += &format!("{gap}{}\n", note.note.trim());
        }
    }
    text
}
