// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use gpui::{RenderImage, SharedString};
use image::{Frame, Rgba, RgbaImage};
use std::sync::Arc;

const COUNT: usize = 100_000;
const COVER_SIZE: (u32, u32) = (256, 384);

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
    folded: String,
}

impl Book {
    fn invented(number: usize) -> Self {
        let first = FIRST[number % FIRST.len()];
        let second = SECOND[number / FIRST.len() % SECOND.len()];
        let author = NAMES[number / 3 % NAMES.len()];
        let title = format!("{first} {second} {}", number + 1);
        Self {
            folded: format!("{title} {author}").to_lowercase(),
            title: title.into(),
            author,
            year: 1900 + number * 13 % 127,
        }
    }
}

pub fn invented() -> Vec<Book> {
    (0..COUNT).map(Book::invented).collect()
}

pub fn search(books: &[Book], query: &str) -> Vec<usize> {
    let query = query.to_lowercase();
    let words: Vec<_> = query.split_whitespace().collect();
    (0..books.len())
        .filter(|&number| words.iter().all(|word| books[number].folded.contains(word)))
        .collect()
}

pub fn cover(number: usize) -> Arc<RenderImage> {
    let (width, height) = COVER_SIZE;
    let shade = |channel: usize| (number * [37, 71, 113][channel] % 120) as u32 + 50;
    let image = RgbaImage::from_fn(width, height, |x, y| {
        let light = 60 * (x + y) / (width + height);
        let ring = (x.abs_diff(width / 2).pow(2) + y.abs_diff(height / 3).pow(2)) / 700;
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
        let books = invented();

        let found = search(&books, "WEBER silent");

        assert!(!found.is_empty());
        for number in found {
            assert!(books[number].title.starts_with("Silent"));
            assert_eq!(books[number].author, "Jonas Weber");
        }
    }

    #[test]
    fn empty_search_finds_everything() {
        let books = invented();

        assert_eq!(search(&books, " ").len(), COUNT);
    }
}
