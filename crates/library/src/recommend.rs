// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

//! What to read next. The algorithm is the one of shlf.bid, and it runs here, so nobody
//! gets the whole library.

use crate::{Catalogue, Fields, Found, Library, Tag, follow, into_text, shelf::plain};
use anyhow::Result;
use reader::{
    Snapshot,
    recommend::{self, InLanguage, Reading, State},
    views::Suggested,
};
use serde_json::Value;
use std::{
    cmp::Reverse,
    collections::{BTreeMap, HashMap, HashSet},
    thread,
};

const FIELDS: [&str; 11] = [
    "title",
    "author",
    "language",
    "shelf",
    "rating",
    "dismissed",
    "removed",
    "added",
    "started",
    "finished",
    "same",
];
/// Of the books that shlf.bid is asked about, each in a request of its own.
const ASKED: usize = 8;
/// The user does not usually read a language that fewer than one of so many books is in.
const RARE: usize = 10;

/// A book of the catalogue that the user has or does not want.
#[derive(Clone, Debug, PartialEq)]
pub struct Own {
    pub reading: Reading,
    pub title: String,
    pub author: String,
    /// Like `de`, or empty if it is not known.
    pub language: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Suggestion {
    pub book: Found,
    pub reason: Reason,
}

/// Books of the user by their titles, topics in the language of the window.
#[derive(Clone, Debug, PartialEq)]
pub enum Reason {
    /// The next book of a series after one of the user.
    Next { series: String, after: String },
    /// Shares topics, the rarest first, with a book of the user. Without internet and
    /// from old answers there can be none.
    Alike { to: String, topics: Vec<String> },
    /// Shares a topic with each of two different books of the user, as title and topic.
    Joins {
        one: (String, String),
        other: (String, String),
    },
}

impl Library {
    /// The books that `Catalogue::recommend` needs to know.
    pub fn own_books(&self) -> Result<Vec<Own>> {
        let same = self.same()?;
        let mut items = BTreeMap::<String, Fields>::new();
        for field in FIELDS {
            for (item, value) in self.store.field(field)? {
                items.entry(item).or_default().insert(field.into(), value);
            }
        }
        let books = items.keys().filter_map(|item| {
            let id = item.strip_prefix("work:")?.parse().ok()?;
            own_book(id, items.get(follow(&same, item))?)
        });
        Ok(books.collect())
    }
}

fn own_book(id: u32, fields: &Fields) -> Option<Own> {
    let is = |name| fields.get(name) == Some(&Value::Bool(true));
    let number = |name| fields.get(name).and_then(Value::as_i64).unwrap_or(0);
    let text = |name| into_text(fields.get(name).cloned().unwrap_or_default());
    let state = match text("shelf").as_str() {
        "Read" => State::Read,
        "Reading" => State::Reading,
        "Want" => State::Want,
        "Abandoned" => State::Abandoned,
        _ => State::Unread,
    };
    let reading = Reading {
        id,
        state,
        rating: number("rating").clamp(0, 5) as u8,
        dismissed: is("dismissed"),
        time: number("added")
            .max(number("started"))
            .max(number("finished")),
    };
    let language = text("language").to_lowercase();
    let language = language.split(['-', '_']).next().unwrap_or_default().into();
    let is_own = reading.dismissed || !is("removed");
    is_own.then(|| Own {
        reading,
        title: text("title"),
        author: text("author"),
        language,
    })
}

impl Catalogue {
    /// Up to `limit` books for the reader of `own`, the best first, in the languages of
    /// these books, or in `language`, the one of the window, if they are not known.
    /// Nothing leaves this computer if the catalogue was downloaded. Else shlf.bid is
    /// asked for books like some of the last liked ones, each in a request of its own.
    pub fn recommend(
        &self,
        own: &[Own],
        language: &str,
        limit: usize,
    ) -> Result<Vec<Suggestion>> {
        let lists = match self.offline() {
            Some(offline) => in_languages(&offline, own, language, limit),
            None => self.ask(own, language)?,
        };
        // Without their names the slugs of topics are still readable.
        let topics = self.tags(language).unwrap_or_default();
        let titles = own.iter().map(|own| (own.reading.id, own.title.as_str()));
        let titles = titles.collect();
        let found = merged(lists, own).into_iter();
        let found = found.filter_map(|it| explained(it, &titles, &topics));
        Ok(found.take(limit).collect())
    }

    /// What shlf.bid suggests to readers of each of the last liked books.
    fn ask(&self, own: &[Own], language: &str) -> Result<Vec<Vec<Suggested>>> {
        let mut liked: Vec<_> =
            own.iter().filter(|it| it.reading.liking() > 0.).collect();
        liked.sort_by_key(|own| Reverse((own.reading.time, own.reading.id)));
        let ask = |own: &Own| -> Result<_> {
            let (id, language) = (own.reading.id, own.language_or(language));
            let mut found = self.suggested(id, language)?;
            // Old answers have no reason, but it is known what was asked.
            for it in &mut found {
                let alike = || recommend::Reason::Alike {
                    to: id,
                    tags: Vec::new(),
                };
                it.reason.get_or_insert_with(alike);
            }
            Ok(found)
        };
        let answers: Vec<_> = thread::scope(|scope| {
            let asked = liked.iter().take(ASKED);
            let threads: Vec<_> = asked.map(|own| scope.spawn(|| ask(own))).collect();
            let answers = threads.into_iter().map(|it| it.join());
            answers
                .map(|it| it.expect("asking does not panic"))
                .collect()
        });
        if answers.iter().all(Result::is_err) {
            return answers.into_iter().collect();
        }
        Ok(answers.into_iter().flatten().collect())
    }
}

impl Own {
    fn language_or<'a>(&'a self, other: &'a str) -> &'a str {
        if self.language.is_empty() {
            other
        } else {
            &self.language
        }
    }
}

/// A list for each language that the user reads, longer for those with more books.
fn in_languages(
    offline: &Snapshot,
    own: &[Own],
    language: &str,
    limit: usize,
) -> Vec<Vec<Suggested>> {
    let mut counts = BTreeMap::<_, usize>::new();
    for own in own.iter().filter(|own| !own.reading.dismissed) {
        *counts.entry(own.language_or(language)).or_default() += 1;
    }
    let known = counts.into_iter().filter_map(|(code, count)| {
        let is_usual = count * RARE >= own.len();
        offline
            .books
            .language(code)
            .filter(|_| is_usual)
            .map(|it| (count, it))
    });
    let mut known: Vec<_> = known.collect();
    known.sort_by_key(|(count, _)| Reverse(*count));
    let all: usize = known.iter().map(|(count, _)| count).sum();

    let readings: Vec<_> = own.iter().map(|own| own.reading.clone()).collect();
    let lists = known.into_iter().map(|(count, language)| {
        let source = InLanguage {
            snapshot: offline,
            language,
        };
        let limit = (limit * count).div_ceil(all);
        source.suggested(&readings, limit)
    });
    lists.collect()
}

/// The books of all lists, each list spread evenly. One book of each author, and none of
/// those the user has, but the next one of a series.
fn merged(lists: Vec<Vec<Suggested>>, own: &[Own]) -> Vec<Suggested> {
    let spread = lists.into_iter().flat_map(|list| {
        let length = list.len() as f64;
        let list = list.into_iter().enumerate();
        list.map(move |(place, it)| (place as f64 / length, it))
    });
    let mut all: Vec<_> = spread.collect();
    all.sort_by(|(one, _), (other, _)| one.total_cmp(other));

    let mut ids: HashSet<_> = own.iter().map(|own| own.reading.id).collect();
    let mut authors: HashSet<_> =
        own.iter().map(|own| plain(first(&own.author))).collect();
    all.retain(|(_, it)| {
        let is_next = matches!(it.reason, Some(recommend::Reason::Next { .. }));
        let author = it.book.authors.first().map(|author| plain(&author.name));
        ids.insert(it.book.id) && (author.is_none_or(|it| authors.insert(it)) || is_next)
    });
    all.into_iter().map(|(_, it)| it).collect()
}

fn first(authors: &str) -> &str {
    authors.split(',').next().unwrap_or_default()
}

/// None if it is about a book that `titles` lacks.
fn explained(
    it: Suggested,
    titles: &HashMap<u32, &str>,
    topics: &HashMap<String, Tag>,
) -> Option<Suggestion> {
    let title = |id| titles.get(&id).map(|title| title.to_string());
    let topic = |slug: &String| topics.get(slug).map_or(slug, |it| &it.label).clone();
    let reason = match it.reason? {
        recommend::Reason::Next { series, after } => Reason::Next {
            series,
            after: title(after)?,
        },
        recommend::Reason::Alike { to, tags } => Reason::Alike {
            to: title(to)?,
            topics: tags.iter().map(topic).collect(),
        },
        recommend::Reason::Joins {
            both: [one, other],
            tags,
        } => Reason::Joins {
            one: (title(one)?, topic(&tags[0])),
            other: (title(other)?, topic(&tags[1])),
        },
    };
    Some(Suggestion {
        book: it.book,
        reason,
    })
}
