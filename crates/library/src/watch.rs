// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

//! Folders whose new books are added by themselves.

use crate::{
    Find, Library, files,
    files::{Known, MAX_BOOK, find_books, read, sha256},
    follow,
};
use anyhow::Result;
use std::{
    collections::{HashMap, HashSet},
    io,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

/// A file that did not change for this long is complete.
pub const SETTLED: Duration = Duration::from_secs(5);
const ADDED_AT_ONCE: usize = 20;

/// The files that were not added yet, as they were at the last look.
#[derive(Default)]
pub struct Watch(HashMap<PathBuf, Waiting>);

struct Waiting {
    state: (i64, i64),
    /// When it was first like this.
    since: Instant,
    is_unreadable: bool,
}

#[derive(Default)]
pub struct Looked {
    pub added: usize,
    /// Whether another look in a few seconds can add more.
    pub is_waiting: bool,
    pub unreadable: Vec<PathBuf>,
}

impl Library {
    /// Adds what is new in the folders. A file must stay the same for `SETTLED`,
    /// because it can still be copied. Each is only taken once, also if it changes later. Not a
    /// step for `undo`: the user did not do it.
    pub fn look(
        &mut self,
        folders: &[PathBuf],
        watch: &mut Watch,
        now: Instant,
        find: Find,
    ) -> Result<Looked> {
        let mut looked = Looked::default();
        let mut ready = Vec::new();
        let mut last = std::mem::take(&mut watch.0);
        for path in self.unseen(folders)? {
            // Some programs make an empty file long before they fill it.
            let Some(state) = files::state(&path).filter(|(size, _)| *size > 0) else {
                continue;
            };
            let known = last.remove(&path).filter(|it| it.state == state);
            let waiting = known.unwrap_or(Waiting {
                state,
                since: now,
                is_unreadable: false,
            });
            if waiting.is_unreadable {
                looked.unreadable.push(path.clone());
            } else if now.duration_since(waiting.since) < SETTLED {
                looked.is_waiting = true;
            } else {
                ready.push(path.clone());
            }
            watch.0.insert(path, waiting);
        }
        if ready.is_empty() {
            return Ok(looked);
        }

        let (mut known, removed) = (self.known()?, self.removed()?);
        let steps = self.undo.len();
        for path in ready {
            if looked.added == ADDED_AT_ONCE {
                looked.is_waiting = true;
                break;
            }
            match self.take_new(&mut known, &removed, &path, find) {
                Ok(is_new) => {
                    self.files.execute(
                        "INSERT OR IGNORE INTO seen VALUES (?)",
                        [path.to_str()],
                    )?;
                    watch.0.remove(&path);
                    looked.added += usize::from(is_new);
                }
                Err(error) => {
                    // Another program can still use it, so that is tried again.
                    if let Some(waiting) = watch.0.get_mut(&path) {
                        waiting.is_unreadable = !error.is::<io::Error>();
                    }
                    looked.unreadable.push(path);
                }
            }
        }
        self.undo.truncate(steps);
        Ok(looked)
    }

    fn unseen(&self, folders: &[PathBuf]) -> Result<Vec<PathBuf>> {
        let mut statement = self.files.prepare("SELECT 1 FROM seen WHERE path = ?")?;
        let mut unseen = Vec::new();
        for path in find_books(folders) {
            if let Some(name) = path.to_str()
                && !statement.exists([name])?
            {
                unseen.push(path);
            }
        }
        Ok(unseen)
    }

    /// Returns false if the library has the book or the user removed it.
    fn take_new(
        &mut self,
        known: &mut Known,
        removed: &HashSet<String>,
        path: &Path,
        find: Find,
    ) -> Result<bool> {
        let hash = sha256(&read(path, MAX_BOOK)?);
        let book = known.files.get(&hash);
        let book = book.map(|book| follow(&known.same, book));
        if book.is_some_and(|book| removed.contains(book)) {
            return Ok(false);
        }
        let is_new = book.is_none();
        self.add_file(known, path, find)?;
        Ok(is_new)
    }
}
