// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use crate::{
    Book, Library, Order,
    files::{MAX_BOOK, read, sha256},
};
use anyhow::Result;
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
};
use walkdir::{DirEntry, WalkDir};

/// How the file of a book is.
#[derive(Clone, Debug, PartialEq)]
pub enum FileState {
    Good,
    /// What is wrong with it.
    Bad(String),
    /// Another device added it, and it did not arrive here yet.
    Elsewhere,
}

impl Library {
    /// Reads the files of all books that have one. Unlike `file`, this does not record
    /// where files are now.
    pub fn check(&self) -> Result<Vec<(Book, FileState)>> {
        let hashes = self.texts("file")?;
        let wanted: HashSet<_> = hashes.values().collect();
        let known: Vec<(PathBuf, String)> = self
            .files
            .prepare("SELECT path, hash FROM files")?
            .query_map([], |row| Ok((row.get::<_, String>(0)?.into(), row.get(1)?)))?
            .collect::<Result<_, _>>()?;

        let entries = WalkDir::new(&self.books).into_iter().flatten();
        let in_folder = entries
            .filter(|entry| entry.file_type().is_file())
            .map(DirEntry::into_path);
        let paths = known.iter().map(|(path, _)| path.clone()).chain(in_folder);
        let mut opened = HashMap::new();
        for path in paths.collect::<HashSet<_>>() {
            let Ok(bytes) = read(&path, MAX_BOOK) else {
                continue;
            };
            let hash = sha256(&bytes);
            if wanted.contains(&hash) {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                let book = formats::open(bytes, &name);
                let state = match book {
                    Ok(_) => FileState::Good,
                    Err(error) => FileState::Bad(format!("{error:#}")),
                };
                opened.insert(hash, state);
            }
        }

        let was_here: HashSet<_> = known.iter().map(|(_, hash)| hash.clone()).collect();
        let still_there = known.into_iter().filter(|(path, _)| path.exists());
        let changed: HashMap<_, _> =
            still_there.map(|(path, hash)| (hash, path)).collect();
        let problem = |hash| match changed.get(hash) {
            Some(path) => format!("changed or not readable: {}", path.display()),
            None => "the file is missing".into(),
        };
        let mut checked = Vec::new();
        for book in self.shelf(Order::Added)?.books {
            let Some(hash) = hashes.get(&book.item) else {
                continue;
            };
            let was_never_here = !was_here.contains(hash)
                && self.store.is_from_another_device(&book.item, "file")?;
            let state = match opened.get(hash) {
                Some(state) => state.clone(),
                None if was_never_here => FileState::Elsewhere,
                None => FileState::Bad(problem(hash)),
            };
            checked.push((book, state));
        }
        Ok(checked)
    }
}
