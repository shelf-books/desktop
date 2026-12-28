// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

//! Copies of the library in a folder, one file each. The files of the books are not in
//! them, but the chosen covers are beside them.

use crate::{Library, files::copy_pictures};
use anyhow::{Context, Result};
use jiff::{ToSpan, ZonedDateTime, civil::DateTime};
use std::{
    cmp::Reverse,
    collections::HashSet,
    fs::{self, File},
    io,
    path::{Path, PathBuf},
};
use sync::Store;
use tempfile::{NamedTempFile, TempPath};

const TIME: &str = "%Y-%m-%d %H-%M-%S";
const COVERS: &str = "Shelf covers";
/// Of older ones, the last of each month is kept.
const KEPT: usize = 10;

#[derive(Clone, Debug, PartialEq)]
pub struct Backup {
    pub path: PathBuf,
    /// By the clock of the computer that made it.
    pub time: DateTime,
    /// Else another computer made it.
    pub is_own: bool,
}

impl Library {
    /// The backups in a folder, the newest first.
    pub fn backups(&self, folder: &Path) -> Result<Vec<Backup>> {
        let mut backups = Vec::new();
        for entry in fs::read_dir(folder)? {
            let path = entry?.path();
            let name = path.file_name().and_then(|name| name.to_str());
            let Some((time, device)) = name.and_then(parse) else {
                continue;
            };
            let is_own = device == self.short_device();
            backups.push(Backup { path, time, is_own });
        }
        backups.sort_by_key(|backup| Reverse(backup.time));
        Ok(backups)
    }

    /// Adds a backup to a folder and deletes old ones of this computer.
    pub fn back_up(&self, folder: &Path) -> Result<()> {
        copy_pictures(&self.covers, &folder.join(COVERS))?;
        let new = NamedTempFile::new_in(folder)?.into_temp_path();
        self.store.back_up(&new)?;
        // SQLite does not wait until it is on the disk.
        File::options().write(true).open(&new)?.sync_all()?;

        let mut time = ZonedDateTime::now().datetime();
        let path = loop {
            let device = self.short_device();
            let name = format!("Shelf {} {device}.db", time.strftime(TIME));
            let path = folder.join(name);
            if !path.exists() {
                break path;
            }
            time = time.checked_add(1.second())?;
        };
        new.persist(path)?;

        let own = self.backups(folder)?.into_iter().filter(|it| it.is_own);
        let mut months = HashSet::new();
        for old in own.skip(KEPT) {
            if !months.insert((old.time.year(), old.time.month())) {
                fs::remove_file(old.path)?;
            }
        }
        Ok(())
    }

    /// Copies a backup for `restore`. Fails if it is damaged.
    pub fn read_backup(&self, backup: &Path) -> Result<TempPath> {
        let folder = self.path.parent().context("The file has no folder")?;
        let mut copy = NamedTempFile::new_in(folder)?;
        // Not `fs::copy`, which would also make it read-only if the backup is.
        io::copy(&mut File::open(backup)?, &mut copy)?;
        let copy = copy.into_temp_path();
        Store::check(&copy)?;
        // Those that are still there count more than a cover that is missing.
        if let Some(folder) = backup.parent() {
            _ = copy_pictures(&folder.join(COVERS), &self.covers);
        }
        Ok(copy)
    }

    /// Makes the library what it was, after a backup of what it is now to `folder`. If
    /// anything fails, nothing changes.
    pub fn restore(&mut self, copy: TempPath, folder: &Path) -> Result<()> {
        self.back_up(folder)?;
        Store::open(&self.path, &self.device)?.restore(&copy)?;
        self.store = Store::open(&self.path, &self.device)?;
        self.undo.clear();
        // What was added after the backup is new again, and books can have other files.
        self.files
            .execute_batch("DELETE FROM seen; DELETE FROM uncovered;")?;
        Ok(())
    }

    fn short_device(&self) -> &str {
        self.device.get(..8).unwrap_or(&self.device)
    }
}

fn parse(name: &str) -> Option<(DateTime, &str)> {
    let name = name.strip_prefix("Shelf ")?.strip_suffix(".db")?;
    let (time, device) = name.rsplit_once(' ')?;
    Some((DateTime::strptime(TIME, time).ok()?, device))
}
