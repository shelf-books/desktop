// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use crate::{
    Tag,
    care::urgency,
    catalogue::{Found, author_of},
};
use jiff::civil::Date;
use memchr::memmem::Finder;
use serde::{Deserialize, Serialize};
use std::{
    cmp::Reverse,
    collections::{BTreeSet, HashMap},
    iter,
    ops::{Range, RangeInclusive},
    sync::{Arc, OnceLock},
};
use unicode_normalization::UnicodeNormalization;

#[derive(Default)]
pub struct Book {
    pub item: String,
    pub title: String,
    pub author: String,
    /// `Reading`, `Want`, `Read`, `Abandoned` or empty.
    pub shelf: String,
    pub added: i64,
    /// The fields of the lists it is on, such as `list:favourites`.
    pub lists: Vec<String>,
    pub language: String,
    pub series: String,
    pub volume: i64,
    /// The slugs of its tags.
    pub tags: Vec<Arc<str>>,
    /// When it was first published.
    pub year: i64,
    pub pages: i64,
    pub rating: i64,
    pub finished: i64,
    /// Every time it was read, the earliest first.
    pub readings: Vec<Reading>,
    /// Only its beginning.
    pub description: String,
    pub has_file: bool,
    pub has_cover: bool,
    /// Who has it, empty if nobody.
    pub lent_to: String,
    pub lent_on: i64,
    /// The same for books that are probably one, and 0 for all others.
    pub twin: usize,
}

/// From when to when a book was read.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Reading {
    pub started: Date,
    /// Today while it is being read.
    pub ended: Date,
    pub is_finished: bool,
}

/// What books have in common. With a value it is a place, such as `author:Jane Austen`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Author,
    Series,
    /// Genres, topics and what else says what kind of book it is.
    Category,
    Tag,
    Language,
    /// The first year of ten.
    Decade,
    Rating,
    /// Also has a value for books on no shelf.
    Shelf,
    /// The number of pages from which on, one of `LENGTHS`.
    Length,
    /// The year, month or day on which it was finished, such as `2026-12`.
    Finished,
    /// The same, but any on which it was being read. Only statistics lead there.
    Reading,
    /// Why it needs care, such as `lent`, `twice` or `author` if that is missing.
    Care,
}

pub const LENGTHS: [i64; 4] = [1, 150, 300, 500];

impl Kind {
    /// What books can be filtered by.
    pub const FILTERS: [Kind; 11] = [
        Kind::Author,
        Kind::Series,
        Kind::Category,
        Kind::Tag,
        Kind::Language,
        Kind::Decade,
        Kind::Rating,
        Kind::Shelf,
        Kind::Length,
        Kind::Finished,
        Kind::Care,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Kind::Author => "author",
            Kind::Series => "series",
            Kind::Category => "category",
            Kind::Tag => "tag",
            Kind::Language => "language",
            Kind::Decade => "decade",
            Kind::Rating => "rating",
            Kind::Shelf => "shelf",
            Kind::Length => "length",
            Kind::Finished => "finished",
            Kind::Reading => "reading",
            Kind::Care => "care",
        }
    }

    pub fn place(self, value: &str) -> String {
        format!("{}:{value}", self.name())
    }

    /// The kind and value of a place.
    pub fn of(place: &str) -> Option<(Kind, &str)> {
        let (name, value) = place.split_once(':')?;
        let mut kinds = Kind::FILTERS.into_iter().chain([Kind::Reading]);
        let kind = kinds.find(|it| it.name() == name)?;
        Some((kind, value))
    }
}

/// One author, series and so on with the number of its books.
#[derive(Clone, Debug, PartialEq)]
pub struct Value {
    pub kind: Kind,
    pub value: String,
    pub label: String,
    pub count: usize,
    /// How many of them were read.
    pub read: usize,
    /// Its number in the catalogue, if that is known.
    pub id: Option<u32>,
}

impl Value {
    pub fn place(&self) -> String {
        self.kind.place(&self.value)
    }
}

impl Book {
    /// Whether it is on a shelf or list. All books are on the one without a name.
    pub fn is_on(&self, place: &str) -> bool {
        if let Some((kind, value)) = Kind::of(place) {
            return match kind {
                Kind::Category | Kind::Tag => self.tags.iter().any(|it| **it == *value),
                Kind::Finished => {
                    period(value).is_some_and(|it| self.is_finished_in(&it))
                }
                Kind::Reading => period(value).is_some_and(|it| self.is_read_in(&it)),
                Kind::Care => self.care().any(|it| it == value),
                _ => self.values(kind).any(|it| it == value),
            };
        }
        place.is_empty() || self.shelf == place || self.lists.iter().any(|it| it == place)
    }

    pub fn authors(&self) -> impl Iterator<Item = &str> {
        self.author.split(", ").filter(|it| !it.is_empty())
    }

    /// Like `de` for `de-AT`.
    pub fn spoken(&self) -> &str {
        self.language.split(['-', '_']).next().unwrap_or_default()
    }

    /// One of `LENGTHS`, or 0 if it is not known.
    pub fn length(&self) -> i64 {
        let shorter = LENGTHS.into_iter().rev().find(|it| *it <= self.pages);
        shorter.unwrap_or(0)
    }

    pub fn finished_on(&self) -> impl Iterator<Item = Date> {
        let finished = self.readings.iter().filter(|it| it.is_finished);
        finished.map(|it| it.ended)
    }

    pub fn is_finished_in(&self, days: &RangeInclusive<Date>) -> bool {
        self.finished_on().any(|day| days.contains(&day))
    }

    pub fn is_read_in(&self, days: &RangeInclusive<Date>) -> bool {
        self.days_read(days).next().is_some()
    }

    /// The first and last day of each reading, as far as they are in `days`.
    pub(crate) fn days_read(
        &self,
        days: &RangeInclusive<Date>,
    ) -> impl Iterator<Item = (Date, Date)> {
        let readings = self.readings.iter().map(|reading| {
            let start = reading.started.max(*days.start());
            (start, reading.ended.min(*days.end()))
        });
        readings.filter(|(start, end)| start <= end)
    }

    /// Tags and categories are both all tags.
    fn values(&self, kind: Kind) -> Box<dyn Iterator<Item = String> + '_> {
        let one =
            |text: &str| Box::new((!text.is_empty()).then(|| text.into()).into_iter());
        let number =
            |number: i64| Box::new((number > 0).then(|| number.to_string()).into_iter());
        match kind {
            Kind::Author => Box::new(self.authors().map(str::to_owned)),
            Kind::Category | Kind::Tag => {
                Box::new(self.tags.iter().map(|it| it.to_string()))
            }
            Kind::Series => one(&self.series),
            Kind::Language => one(self.spoken()),
            Kind::Shelf => Box::new([self.shelf.clone()].into_iter()),
            Kind::Length => number(self.length()),
            Kind::Finished => {
                let years = self.finished_on().map(|it| it.year());
                let years: BTreeSet<_> = years.collect();
                Box::new(years.into_iter().map(|it| it.to_string()))
            }
            Kind::Reading => Box::new(iter::empty()),
            Kind::Care => Box::new(self.care().map(str::to_owned)),
            Kind::Decade => number(self.year / 10 * 10),
            Kind::Rating => number(self.rating),
        }
    }
}

/// The days of a year, month or day, such as `2026`, `2026-12` or `2026-12-27`.
pub(crate) fn period(text: &str) -> Option<RangeInclusive<Date>> {
    let first = format!("{text}{}", "0000-01-01".get(text.len()..)?);
    let first = first.parse::<Date>().ok()?;
    let last = match text.len() {
        4 => first.last_of_year(),
        7 => first.last_of_month(),
        _ => first,
    };
    Some(first..=last)
}

/// Whether a book has one of the places of every kind there is in `filter`.
pub fn matches(book: &Book, filter: &BTreeSet<String>) -> bool {
    let kind = |place: &String| Kind::of(place).map(|(kind, _)| kind);
    filter.iter().all(|place| {
        book.is_on(place)
            || filter
                .iter()
                .any(|other| kind(other) == kind(place) && book.is_on(other))
    })
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
pub enum Order {
    /// The newest first.
    #[default]
    Added,
    Title,
    /// By the last name of the first author.
    Author,
    Shelf,
    Series,
    /// Those below the newest, best or longest first.
    Year,
    Rating,
    Pages,
    /// Those read last first.
    Finished,
    Language,
}

impl Order {
    /// Whether the largest value is the first one.
    pub fn is_falling(self) -> bool {
        use Order::{Added, Finished, Pages, Rating, Year};
        [Added, Year, Rating, Pages, Finished].contains(&self)
    }

    /// Whether a book has nothing to sort it by. Those are always the last ones.
    fn is_missing(self, book: &Book) -> bool {
        match self {
            Order::Added => book.added == 0,
            Order::Title => false,
            Order::Author => book.author.is_empty(),
            Order::Shelf => book.shelf.is_empty(),
            Order::Series => book.series.is_empty(),
            Order::Year => book.year == 0,
            Order::Rating => book.rating == 0,
            Order::Pages => book.pages == 0,
            Order::Finished => book.finished == 0,
            Order::Language => book.language.is_empty(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct Sort {
    pub order: Order,
    pub is_reversed: bool,
}

impl From<Order> for Sort {
    fn from(order: Order) -> Sort {
        let is_reversed = false;
        Sort { order, is_reversed }
    }
}

/// What lists and the search need of all books.
#[derive(Default)]
pub struct Shelf {
    pub books: Vec<Book>,
    /// Title and author of all books without case and accents, a line each.
    text: String,
    line_ends: Vec<usize>,
    /// By their slugs.
    pub tags: HashMap<String, Tag>,
    /// All authors, series, categories and tags without case and accents.
    names: OnceLock<Vec<(String, Value)>>,
    /// How many books were removed and are not among these.
    pub removed: usize,
}

impl Shelf {
    pub(crate) fn new(
        mut books: Vec<Book>,
        sort: Sort,
        tags: HashMap<String, Tag>,
    ) -> Shelf {
        books.sort_by_key(|book| Reverse(book.added));
        match sort.order {
            Order::Added => {}
            Order::Title => books.sort_by_cached_key(|book| plain(&book.title)),
            Order::Author => books.sort_by_cached_key(|book| {
                let first = book.author.split(',').next().unwrap_or_default();
                let last_name = first.split_whitespace().next_back().unwrap_or_default();
                (plain(last_name), plain(&book.author), plain(&book.title))
            }),
            Order::Shelf => books.sort_by_key(|book| {
                let shelves = ["Reading", "Want", "Read", "Abandoned"];
                shelves.iter().position(|it| *it == book.shelf)
            }),
            Order::Series => {
                books.sort_by_cached_key(|book| (plain(&book.series), book.volume));
            }
            Order::Year => books.sort_by_key(|book| Reverse(book.year)),
            Order::Rating => books.sort_by_key(|book| Reverse(book.rating)),
            Order::Pages => books.sort_by_key(|book| Reverse(book.pages)),
            Order::Finished => books.sort_by_key(|book| Reverse(book.finished)),
            Order::Language => {
                books.sort_by(|one, other| one.language.cmp(&other.language))
            }
        }
        if sort.is_reversed {
            books.reverse();
        }
        books.sort_by_key(|book| sort.order.is_missing(book));

        Shelf::with(books, tags)
    }

    fn with(books: Vec<Book>, tags: HashMap<String, Tag>) -> Shelf {
        let mut text = String::new();
        let mut line_ends = Vec::with_capacity(books.len());
        for book in &books {
            let line = format!("{} {} {}\n", book.title, book.author, book.series);
            text += &plain(&line);
            line_ends.push(text.len());
        }
        Shelf {
            books,
            text,
            line_ends,
            tags,
            names: OnceLock::new(),
            removed: 0,
        }
    }

    /// Books of the catalogue, in their order. Those in `own` are on its shelves.
    pub fn of_catalogue(found: Vec<Found>, own: &Shelf) -> Shelf {
        let known = own.books.iter().map(|book| (book.item.as_str(), book));
        let known: HashMap<_, _> = known.collect();
        let books = found.into_iter().map(|found| {
            let item = format!("work:{}", found.id);
            let known = known.get(item.as_str());
            Book {
                author: author_of(&found),
                shelf: known.map(|it| it.shelf.clone()).unwrap_or_default(),
                added: known.map_or(0, |it| it.added),
                rating: known.map_or(0, |it| it.rating),
                has_file: known.is_some_and(|it| it.has_file),
                title: found.title,
                language: found.language,
                year: found.year.unwrap_or(0).into(),
                item,
                ..Book::default()
            }
        });
        Shelf::with(books.collect(), own.tags.clone())
    }

    /// All authors, series and so on of these books, those with the most books first.
    pub fn values(&self, kind: Kind, among: &[usize]) -> Vec<Value> {
        // How many books there are and how many of them were read.
        let mut counts = HashMap::<String, (usize, usize)>::new();
        for book in among.iter().filter_map(|&index| self.books.get(index)) {
            for value in book.values(kind) {
                let (count, read) = counts.entry(value).or_default();
                *count += 1;
                *read += usize::from(book.shelf == "Read");
            }
        }
        if matches!(kind, Kind::Category | Kind::Tag) {
            let is_category =
                |slug: &String| self.tags.get(slug).is_some_and(Tag::is_category);
            counts.retain(|slug, _| is_category(slug) == (kind == Kind::Category));
        }
        let mut values: Vec<_> = counts
            .into_iter()
            .map(|(value, (count, read))| Value {
                kind,
                label: self.label(kind, &value),
                value,
                count,
                read,
                id: None,
            })
            .collect();
        values.sort_by_cached_key(|it| (Reverse(it.count), plain(&it.label)));
        if kind == Kind::Care {
            values.sort_by_key(|it| urgency(&it.value));
        }
        values
    }

    /// The authors, series, categories and tags of all books whose name has a word that
    /// starts with `query`, those that start with it themselves first.
    pub fn named(&self, query: &str, limit: usize) -> Vec<Value> {
        let kinds = [Kind::Author, Kind::Series, Kind::Category, Kind::Tag];
        let names = self.names.get_or_init(|| {
            let all: Vec<_> = (0..self.books.len()).collect();
            let values = kinds.into_iter().flat_map(|kind| self.values(kind, &all));
            values.map(|value| (plain(&value.label), value)).collect()
        });
        let query = plain(query.trim());
        let later = format!(" {query}");
        let found = names.iter().filter(|(name, _)| {
            !query.is_empty() && (name.starts_with(&query) || name.contains(&later))
        });
        let mut found: Vec<_> = found.collect();
        let rank = |(name, value): &&(String, Value)| {
            (!name.starts_with(&query), Reverse(value.count))
        };
        found.sort_by_key(rank);
        found
            .into_iter()
            .take(limit)
            .map(|it| it.1.clone())
            .collect()
    }

    /// How a value is shown. Languages, shelves and ratings are named by the window.
    pub fn label(&self, kind: Kind, value: &str) -> String {
        let tag = self.tags.get(value);
        match (kind, tag) {
            (Kind::Category | Kind::Tag, Some(tag)) => tag.label.clone(),
            _ => value.into(),
        }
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
pub fn plain(text: &str) -> String {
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
