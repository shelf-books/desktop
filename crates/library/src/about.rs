// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

//! What the catalogue says about the books of the library. It is not in the store,
//! because every device can ask the catalogue itself.

use crate::{Catalogue, Library, is_book};
use anyhow::Result;
use jiff::Timestamp;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    thread,
};

const FRESH: i64 = 90 * 24 * 60 * 60 * 1000;
/// Threads for what the catalogue said about all books.
const READERS: usize = 4;
/// Enough for the row of a table.
const SHORT_DESCRIPTION: usize = 160;

/// A genre, topic or theme by its address in the catalogue, or a tag of the user.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct Tag {
    pub slug: String,
    pub label: String,
    /// `genre`, `topic`, `theme` and others. Empty for a tag of the user.
    #[serde(default)]
    pub category: String,
}

impl Tag {
    /// Whether it says what kind of book it is and not only what occurs in it.
    pub fn is_category(&self) -> bool {
        !["", "theme"].contains(&self.category.as_str())
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct About {
    pub series: String,
    pub volume: i64,
    pub tags: Vec<String>,
    pub year: i64,
    pub pages: i64,
    pub description: String,
}

impl Catalogue {
    /// About a book, and its tags. A book the catalogue lacks is one without anything.
    pub fn about(
        &self,
        id: u32,
        language: &str,
        tags: &HashMap<String, Tag>,
    ) -> Result<(About, Vec<Tag>)> {
        let work = match self.work(id, language) {
            Err(error) if self.is_offline() || is_missing(&error) => Value::Null,
            work => work?,
        };
        let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
        let number = |value: &Value| value.as_i64().unwrap_or(0);
        let found = work["tags"].as_array().into_iter().flatten().map(|tag| {
            let slug = text(&tag["slug"]);
            let known = tags.get(&slug).cloned();
            known.unwrap_or_else(|| Tag {
                label: text(&tag["label"]),
                category: "theme".into(),
                slug,
            })
        });
        let found: Vec<_> = found.collect();
        let year = match work["first_published"].as_i64() {
            Some(year) => year,
            None => number(&work["year"]),
        };
        let description = text(&work["description"]["text"]).replace('*', "");
        let words: Vec<_> = description.split_whitespace().collect();
        let description = words.join(" ");
        let about = About {
            series: text(&work["series"]["name"]),
            volume: number(&work["series"]["position"]),
            tags: found.iter().map(|tag| tag.slug.clone()).collect(),
            year,
            pages: number(&work["pages"]),
            description: description.chars().take(SHORT_DESCRIPTION).collect(),
        };
        Ok((about, found))
    }
}

pub(crate) fn is_missing(error: &anyhow::Error) -> bool {
    let error = error.downcast_ref::<ureq::Error>();
    matches!(error, Some(ureq::Error::StatusCode(404)))
}

impl Library {
    /// The numbers of books that the catalogue was not asked about for a long time, or
    /// only in another language.
    pub fn unknown(&self, language: &str) -> Result<Vec<u32>> {
        let oldest = Timestamp::now().as_millisecond() - FRESH;
        let known: HashSet<String> = self
            .files
            .prepare("SELECT item FROM about WHERE language = ? AND time > ?")?
            .query_map(params![language, oldest], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        let removed = self.removed()?;
        let books = self.texts("title")?.into_keys();
        let books = books.filter(|it| !known.contains(it) && !removed.contains(it));
        let numbers = books.filter_map(|it| it.strip_prefix("work:")?.parse().ok());
        Ok(numbers.collect())
    }

    /// Keeps what the catalogue answered.
    pub fn learn(
        &self,
        language: &str,
        answers: &[(u32, (About, Vec<Tag>))],
    ) -> Result<()> {
        let now = Timestamp::now().as_millisecond();
        let transaction = self.files.unchecked_transaction()?;
        for (id, (about, tags)) in answers {
            transaction.execute(
                "INSERT OR REPLACE INTO about VALUES (?, ?, ?, ?)",
                params![
                    format!("work:{id}"),
                    language,
                    now,
                    serde_json::to_string(about)?
                ],
            )?;
            for tag in tags {
                transaction.execute(
                    "INSERT OR REPLACE INTO tags VALUES (?, ?, ?)",
                    params![tag.slug, tag.label, tag.category],
                )?;
            }
        }
        Ok(transaction.commit()?)
    }

    /// In the order of the items.
    pub(crate) fn abouts(&self) -> Result<Vec<(String, About)>> {
        let rows: Vec<(String, String)> = self
            .files
            .prepare("SELECT item, about FROM about ORDER BY item")?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<_, _>>()?;
        let read = |(item, about): &(String, String)| {
            Ok((item.clone(), serde_json::from_str(about)?))
        };
        let size = rows.len().div_ceil(READERS).max(1);
        let parts: Vec<Result<Vec<_>>> = thread::scope(|scope| {
            let parts = rows.chunks(size);
            let threads: Vec<_> = parts
                .map(|part| scope.spawn(move || part.iter().map(read).collect()))
                .collect();
            let parts = threads.into_iter();
            parts
                .map(|it| it.join().expect("reading does not panic"))
                .collect()
        });
        let mut abouts = Vec::with_capacity(rows.len());
        for part in parts {
            abouts.extend(part?);
        }
        Ok(abouts)
    }

    pub(crate) fn tags(&self) -> Result<HashMap<String, Tag>> {
        let mut tags: HashMap<String, Tag> = self
            .files
            .prepare("SELECT slug, label, category FROM tags")?
            .query_map([], |row| {
                let slug: String = row.get(0)?;
                let (label, category) = (row.get(1)?, row.get(2)?);
                Ok((
                    slug.clone(),
                    Tag {
                        slug,
                        label,
                        category,
                    },
                ))
            })?
            .collect::<Result<_, _>>()?;
        for (item, field, label) in self.store.fields("tag:")? {
            let slug = field["tag:".len()..].to_owned();
            let label = label.as_str().unwrap_or_default().to_owned();
            if is_book(&item) && !label.is_empty() {
                tags.entry(slug.clone()).or_insert(Tag {
                    slug,
                    label,
                    category: String::new(),
                });
            }
        }
        Ok(tags)
    }
}

/// The field and value that give a book a tag. An empty value takes away one of the
/// catalogue, null one of the user.
pub fn tag(name: &str) -> (String, Value) {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    (format!("tag:{}", reader::views::slug(&name)), name.into())
}
