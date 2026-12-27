// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use memchr::memmem::Finder;
use std::{cmp::Reverse, ops::Range};
use unicode_normalization::UnicodeNormalization;

pub struct Book {
    pub item: String,
    pub title: String,
    pub author: String,
    /// `Reading`, `Want`, `Read`, `Abandoned` or empty.
    pub shelf: String,
    pub added: i64,
    /// The fields of the lists it is on, such as `list:favourites`.
    pub lists: Vec<String>,
}

impl Book {
    /// Whether it is on a shelf or list. All books are on the one without a name.
    pub fn is_on(&self, place: &str) -> bool {
        place.is_empty() || self.shelf == place || self.lists.iter().any(|it| it == place)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Order {
    /// The newest first.
    #[default]
    Added,
    Title,
    /// By the last name of the first author.
    Author,
    Shelf,
}

/// What lists and the search need of all books.
#[derive(Default)]
pub struct Shelf {
    pub books: Vec<Book>,
    /// Title and author of all books without case and accents, a line each.
    text: String,
    line_ends: Vec<usize>,
}

impl Shelf {
    pub(crate) fn new(mut books: Vec<Book>, order: Order) -> Shelf {
        books.sort_by_key(|book| Reverse(book.added));
        match order {
            Order::Added => {}
            Order::Title => books.sort_by_cached_key(|book| plain(&book.title)),
            Order::Author => books.sort_by_cached_key(|book| {
                let first = book.author.split(',').next().unwrap_or_default();
                let last_name = first.split_whitespace().next_back().unwrap_or_default();
                (plain(last_name), plain(&book.author), plain(&book.title))
            }),
            Order::Shelf => books.sort_by_key(|book| {
                let shelves = ["Reading", "Want", "Read", "Abandoned"];
                shelves.iter().position(|it| *it == book.shelf).unwrap_or(4)
            }),
        }

        let mut shelf = Shelf::default();
        for book in &books {
            shelf.text += &plain(&format!("{} {}\n", book.title, book.author));
            shelf.line_ends.push(shelf.text.len());
        }
        Shelf { books, ..shelf }
    }

    /// The indexes of all books that have every word.
    pub fn search(&self, query: &str) -> Vec<usize> {
        let query = plain(query);
        let mut words: Vec<_> = query.split_whitespace().collect();
        // Long words are rare, so few lines need a second look.
        words.sort_by_key(|word| Reverse(word.len()));
        let Some((longest, others)) = words.split_first() else {
            return (0..self.books.len()).collect();
        };

        let finder = Finder::new(longest);
        let others: Vec<_> = others.iter().map(Finder::new).collect();
        let text = self.text.as_bytes();
        let mut found = Vec::new();
        let mut start = 0;
        let mut number = 0;
        while let Some(offset) = finder.find(&text[start..]) {
            while self.line_ends[number] <= start + offset {
                number += 1;
            }
            let line = self.line(number);
            let has = |word: &Finder| word.find(&text[line.clone()]).is_some();
            if others.iter().all(has) {
                found.push(number);
            }
            start = line.end;
        }
        found
    }

    fn line(&self, number: usize) -> Range<usize> {
        let start = number.checked_sub(1).map_or(0, |last| self.line_ends[last]);
        start..self.line_ends[number]
    }
}

/// Lower case without accents.
pub(crate) fn plain(text: &str) -> String {
    let text = text.to_lowercase();
    if text.is_ascii() {
        return text;
    }

    let letters = text
        .nfkd()
        .filter(|it| !('\u{300}'..='\u{36f}').contains(it));
    let mut plain = String::with_capacity(text.len());
    for letter in letters {
        match letter {
            'ß' => plain += "ss",
            'æ' => plain += "ae",
            'œ' => plain += "oe",
            'ø' => plain.push('o'),
            'ł' => plain.push('l'),
            'đ' => plain.push('d'),
            'ı' => plain.push('i'),
            _ => plain.push(letter),
        }
    }
    plain
}
