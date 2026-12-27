// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use gpui::{RenderImage, SharedString};
use image::{Frame, Rgba, RgbaImage};
use memchr::memmem::Finder;
use std::{ops::Range, sync::Arc};

const COUNT: usize = 100_000;

const FIRST: [&str; 20] = [
    "Silent", "Golden", "Lost", "Winter", "Paper", "Hidden", "Burning", "Blue", "Last",
    "Hollow", "Distant", "Broken", "Quiet", "Iron", "Glass", "Wild", "Second", "Salt",
    "Northern", "Borrowed",
];
const SECOND: [&str; 20] = [
    "Garden", "River", "Library", "Harbour", "Letters", "Forest", "Clock", "Island",
    "Mirror", "Orchard", "Bridge", "Lantern", "Archive", "Summer", "Mountain", "Station",
    "Shore", "Kingdom", "Atlas", "Room",
];
const NAMES: [&str; 12] = [
    "Ada Lindholm",
    "Jonas Weber",
    "Mina Sato",
    "Omar Haddad",
    "Clara Novak",
    "Luis Prado",
    "Ines Moreau",
    "Tomasz Zielinski",
    "Leila Karimi",
    "Erik Dahl",
    "Nora Quinn",
    "Ivo Marin",
];

pub struct Book {
    pub title: SharedString,
    pub author: &'static str,
    pub year: usize,
}

/// Keeps only what the search needs. Books are made when they are shown.
pub struct Library {
    /// Title and author of all books in lower case, a line each.
    text: String,
    line_ends: Vec<u32>,
}

impl Book {
    fn invented(number: usize) -> Self {
        let first = FIRST[number % FIRST.len()];
        let second = SECOND[number / FIRST.len() % SECOND.len()];
        let author = NAMES[number / 3 % NAMES.len()];
        let title = format!("{first} {second} {}", number + 1);
        Self {
            title: title.into(),
            author,
            year: 1900 + number * 13 % 127,
        }
    }
}

impl Library {
    pub fn invented() -> Self {
        let mut text = String::new();
        let mut line_ends = Vec::with_capacity(COUNT);
        for number in 0..COUNT {
            let book = Book::invented(number);
            let line = format!("{} {}\n", book.title, book.author);
            text.push_str(&line.to_lowercase());
            line_ends.push(text.len() as u32);
        }
        text.shrink_to_fit();
        Self { text, line_ends }
    }

    pub fn len(&self) -> usize {
        self.line_ends.len()
    }

    pub fn book(&self, number: usize) -> Book {
        Book::invented(number)
    }

    pub fn search(&self, query: &str) -> Vec<usize> {
        let query = query.to_lowercase();
        let mut words: Vec<_> = query.split_whitespace().collect();
        // Long words are rare, so few lines need a second look.
        words.sort_by_key(|word| std::cmp::Reverse(word.len()));
        let Some((longest, others)) = words.split_first() else {
            return (0..self.len()).collect();
        };

        let finder = Finder::new(longest);
        let others: Vec<_> = others.iter().map(Finder::new).collect();
        let text = self.text.as_bytes();
        let mut found = Vec::new();
        let mut start = 0;
        let mut number = 0;
        while let Some(offset) = finder.find(&text[start..]) {
            while self.line(number).end <= start + offset {
                number += 1;
            }
            let line = self.line(number);
            if others
                .iter()
                .all(|word| word.find(&text[line.clone()]).is_some())
            {
                found.push(number);
            }
            start = line.end;
        }
        found
    }

    fn line(&self, number: usize) -> Range<usize> {
        let start = number.checked_sub(1).map_or(0, |last| self.line_ends[last]);
        start as usize..self.line_ends[number] as usize
    }
}

pub fn cover(number: usize, width: u32, height: u32) -> Arc<RenderImage> {
    let shade = |channel: usize| (number * [37, 71, 113][channel] % 120) as u32 + 50;
    let scale = 256.0 / width as f32;
    let image = RgbaImage::from_fn(width, height, |x, y| {
        let light = 60 * (x + y) / (width + height);
        let distance = x.abs_diff(width / 2).pow(2) + y.abs_diff(height / 3).pow(2);
        let ring = (distance as f32 * scale * scale / 700.0) as u32;
        let glow = 40u32.saturating_sub(ring);
        let [blue, green, red] = [0, 1, 2].map(|c| (shade(c) + light + glow) as u8);
        Rgba([blue, green, red, 255])
    });
    Arc::new(RenderImage::new([Frame::new(image)]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_needs_every_word_in_any_case_and_order() {
        let library = Library::invented();

        let found = library.search("WEBER silent");

        assert!(!found.is_empty());
        for number in found {
            assert!(library.book(number).title.starts_with("Silent"));
            assert_eq!(library.book(number).author, "Jonas Weber");
        }
    }

    #[test]
    fn search_finds_the_first_and_last_book_once() {
        let library = Library::invented();

        assert_eq!(
            library.search("ada garden silent 1"),
            search_slowly(&library)
        );
        assert_eq!(library.search("100000"), [COUNT - 1]);
    }

    fn search_slowly(library: &Library) -> Vec<usize> {
        let matches = |book: Book| {
            let text = format!("{} {}", book.title, book.author).to_lowercase();
            ["ada", "garden", "silent", "1"]
                .iter()
                .all(|word| text.contains(word))
        };
        (0..COUNT)
            .filter(|&number| matches(library.book(number)))
            .collect()
    }

    #[test]
    fn empty_search_finds_everything() {
        let library = Library::invented();

        assert_eq!(library.search(" ").len(), COUNT);
    }
}
