// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

//! What was read in a year or in all of them, and how far the goals are.

use crate::shelf::{Book, Kind, Shelf, Value, period};
use jiff::{ToSpan, civil::Date};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet},
    ops::RangeInclusive,
};

/// The goal for pages a day. All others are books a year, by where they have to be, see
/// `Book::is_on`.
pub const PAGES_A_DAY: &str = "pages";
/// More are too narrow side by side. Each year also has a page of its own.
const YEARS: usize = 12;
const DAYS_BACK: i64 = 29;

/// How many pages or books, by the place.
pub type Goals = BTreeMap<String, u32>;

#[derive(Default)]
pub struct Statistics {
    /// None for all.
    pub year: Option<i16>,
    /// Those with something in them and this one, the newest first.
    pub years: Vec<i16>,
    pub pages: i64,
    /// Those that were finished.
    pub books: Vec<usize>,
    pub reading_days: usize,
    pub rating: Option<f64>,
    /// The months of the year, or the last years.
    pub parts: Vec<Part>,
    /// Of the year.
    pub days: Vec<Day>,
    /// Categories, authors, languages and ratings of the finished books.
    pub values: [Vec<Value>; 4],
    pub goals: Vec<Goal>,
    /// Of all books.
    pub categories: Vec<Value>,
}

/// A month or year.
pub struct Part {
    /// The value for `Kind::Finished` and `Kind::Reading`.
    pub value: String,
    pub pages: i64,
    pub finished: usize,
    /// How many books were being read.
    pub open: usize,
}

pub struct Day {
    pub date: Date,
    pub pages: i64,
    pub open: usize,
    /// Pages were read or a book was finished.
    pub is_reading_day: bool,
}

pub struct Goal {
    pub place: String,
    pub amount: u32,
    /// Books this year, or pages today.
    pub done: usize,
    /// Books more than needed by now, or fewer.
    pub ahead: i64,
    /// On how many of the last 30 days so many pages were read.
    pub reached: usize,
}

impl Statistics {
    /// `pages` are those of `Library::days`.
    pub fn new(
        shelf: &Shelf,
        pages: &BTreeMap<String, i64>,
        year: Option<i16>,
        goals: &Goals,
        today: Date,
    ) -> Statistics {
        let pages = pages.iter().filter(|(_, pages)| **pages > 0);
        let pages = pages.filter_map(|(day, pages)| Some((day.parse().ok()?, *pages)));
        let pages: BTreeMap<Date, i64> = pages.collect();
        let finished = shelf.books.iter().flat_map(Book::finished_on);
        let reading_days: BTreeSet<_> = pages.keys().copied().chain(finished).collect();
        let years = reading_days.iter().map(|day| day.year());
        let years: BTreeSet<_> = years.chain([today.year()]).collect();
        let years: Vec<_> = years.into_iter().rev().collect();

        let days = year.and_then(|year| period(&format!("{year:04}")));
        let all = Date::MIN..=Date::MAX;
        let span = days.clone().unwrap_or(all);
        let is_among = |book: &Book| match &days {
            Some(days) => book.is_finished_in(days),
            // Some have no date.
            None => book.shelf == "Read",
        };
        let books = shelf.books.iter().enumerate();
        let books = books.filter(|(_, book)| is_among(book));
        let books: Vec<_> = books.map(|(place, _)| place).collect();
        let kinds = [Kind::Category, Kind::Author, Kind::Language, Kind::Rating];
        let mut values = kinds.map(|kind| shelf.values(kind, &books));
        values[3].sort_by(|one, other| other.value.cmp(&one.value));

        let ratings = books.iter().map(|&book| shelf.books[book].rating);
        let ratings: Vec<_> = ratings.filter(|it| *it > 0).collect();
        let sum = ratings.iter().sum::<i64>() as f64;
        let parts = match year {
            Some(year) => (1..=12).map(|it| format!("{year:04}-{it:02}")).collect(),
            None => {
                let last = years.iter().take(YEARS).rev();
                last.map(|year| format!("{year:04}")).collect::<Vec<_>>()
            }
        };
        let everything: Vec<_> = (0..shelf.books.len()).collect();
        Statistics {
            year,
            pages: total(&pages, &span),
            reading_days: reading_days.range(span).count(),
            rating: (!ratings.is_empty()).then_some(sum / ratings.len() as f64),
            parts: parts
                .into_iter()
                .filter_map(|it| Part::new(it, shelf, &pages))
                .collect(),
            days: days.map_or(Vec::new(), |days| {
                let open = open_books(shelf, &days);
                let dates = days.start().series(1.day()).zip(open);
                let days = dates.map(|(date, open)| Day {
                    date,
                    pages: pages.get(&date).copied().unwrap_or(0),
                    open,
                    is_reading_day: reading_days.contains(&date),
                });
                days.collect()
            }),
            goals: goals
                .iter()
                .map(|(place, amount)| Goal::new(place, *amount, shelf, &pages, today))
                .collect(),
            categories: shelf.values(Kind::Category, &everything),
            years,
            books,
            values,
        }
    }

    /// The finished books, the best and then the last ones first.
    pub fn best<'a>(&self, shelf: &'a Shelf) -> Vec<&'a Book> {
        let books = self.books.iter().filter_map(|&book| shelf.books.get(book));
        let mut books: Vec<_> = books.collect();
        books.sort_by_key(|book| Reverse((book.rating, book.finished)));
        books
    }
}

impl Part {
    fn new(value: String, shelf: &Shelf, pages: &BTreeMap<Date, i64>) -> Option<Part> {
        let days = period(&value)?;
        let books = || shelf.books.iter();
        Some(Part {
            pages: total(pages, &days),
            finished: books().filter(|it| it.is_finished_in(&days)).count(),
            open: books().filter(|it| it.is_read_in(&days)).count(),
            value,
        })
    }
}

impl Goal {
    fn new(
        place: &str,
        amount: u32,
        shelf: &Shelf,
        pages: &BTreeMap<Date, i64>,
        today: Date,
    ) -> Goal {
        let mut goal = Goal {
            place: place.into(),
            amount,
            done: 0,
            ahead: 0,
            reached: 0,
        };
        if place == PAGES_A_DAY {
            let first = today.saturating_sub(DAYS_BACK.days());
            let last_days = pages.range(first..=today);
            goal.reached = last_days.filter(|it| *it.1 >= amount.into()).count();
            goal.done = pages.get(&today).map_or(0, |pages| *pages as usize);
            return goal;
        }
        let year = today.first_of_year()..=today.last_of_year();
        let books = shelf.books.iter().filter(|it| it.is_finished_in(&year));
        goal.done = books.filter(|book| book.is_on(place)).count();
        let needed = i64::from(amount) * i64::from(today.day_of_year());
        goal.ahead = goal.done as i64 - needed / i64::from(today.days_in_year());
        goal
    }
}

fn total(pages: &BTreeMap<Date, i64>, days: &RangeInclusive<Date>) -> i64 {
    let pages = pages.range(days.clone()).map(|(_, pages)| *pages);
    pages.fold(0, i64::saturating_add)
}

/// How many books were being read on each day.
fn open_books(shelf: &Shelf, days: &RangeInclusive<Date>) -> Vec<usize> {
    let mut open = vec![0; usize::from(days.end().day_of_year().unsigned_abs())];
    for book in &shelf.books {
        // Two readings of one book can share a day.
        let mut last = 0;
        for (start, end) in book.days_read(days) {
            let [start, end] =
                [start, end].map(|day| usize::from(day.day_of_year().unsigned_abs()));
            for day in open.iter_mut().take(end).skip(last.max(start - 1)) {
                *day += 1;
            }
            last = last.max(end);
        }
    }
    open
}
