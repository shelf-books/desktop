// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use crate::{settings::Settings, texts::TEXTS};
use anyhow::{Context, Result, ensure};
use library::{Catalogue, Library, device_id, new_item, replace_file};
use std::{
    fs::{self, DirEntry, File},
    io,
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool},
};

/// Where everything is on this computer.
#[derive(Clone)]
pub struct Folders {
    /// The libraries and the key of this device, as `sync` expects them.
    pub data: PathBuf,
    /// Can be deleted at any time.
    pub cache: PathBuf,
    /// For books, unless the user chose another folder.
    pub books: PathBuf,
}

impl Folders {
    pub fn of_system() -> Result<Folders> {
        let documents = dirs::document_dir().or_else(dirs::home_dir);
        Ok(Folders {
            data: dirs::data_local_dir()
                .context("no data folder")?
                .join("shelf"),
            cache: dirs::cache_dir().context("no cache folder")?.join("shelf"),
            books: documents.context("no home folder")?.join("Shelf"),
        })
    }

    pub fn inside(folder: &Path) -> Folders {
        let [data, cache, books] =
            ["data", "cache", "books"].map(|name| folder.join(name));
        Folders { data, cache, books }
    }

    /// How books look on this computer.
    pub fn look(&self) -> PathBuf {
        self.data.join("look.json")
    }

    pub fn settings(&self) -> PathBuf {
        self.data.join("settings.json")
    }

    /// Where new books go. A folder the user chose can be on a disk that is not there.
    pub fn books_folder(&self) -> PathBuf {
        let chosen = Settings::read(&self.settings()).books;
        let chosen = chosen.filter(|folder| folder.is_dir());
        chosen.unwrap_or_else(|| self.books.clone())
    }

    /// Unless the user chose another folder.
    pub fn usual_backups(&self) -> PathBuf {
        self.data.join("backups")
    }

    pub fn backups(&self) -> Result<PathBuf> {
        if let Some(chosen) = Settings::read(&self.settings()).backup_folder {
            ensure!(chosen.is_dir(), TEXTS.shared_missing);
            return Ok(chosen);
        }
        let usual = self.usual_backups();
        fs::create_dir_all(&usual)?;
        Ok(usual)
    }

    /// See `Catalogue::open`.
    pub fn catalogue(&self, is_online: Arc<AtomicBool>) -> Catalogue {
        let answers = self.cache.join("answers");
        Catalogue::open(answers, self.data.join("catalogue"), is_online)
    }

    pub fn open(&self) -> Result<Library> {
        fs::create_dir_all(&self.data)?;
        // Else two first starts at the same time could make two libraries.
        let lock = File::create(self.data.join("lock"))?;
        lock.lock()?;

        let device = device_id(&self.data)?;
        let path = match self.library()? {
            Some(path) => path,
            // Random, so paired computers can tell their libraries apart.
            None => self.library_file(&new_item("")?.replace(':', "")),
        };
        let library = Library::open(&path, &self.books_folder(), &device)?;
        if !self.chosen().exists() {
            self.choose(library.id())?;
        }
        Ok(library)
    }

    /// Opens the library of another computer, which gets all books of `old` and is the
    /// one of this computer from now on. The file of `old` stays as a backup.
    pub fn join(&self, id: &str, old: &Library) -> Result<Library> {
        let device = device_id(&self.data)?;
        let path = self.library_file(id);
        let library = Library::open(&path, &self.books_folder(), &device)?;
        library.take_over(old)?;
        self.choose(id)?;
        Ok(library)
    }

    /// Has the id of the library in use, because there can be older ones.
    fn chosen(&self) -> PathBuf {
        self.data.join("library")
    }

    fn choose(&self, id: &str) -> Result<()> {
        replace_file(&self.chosen(), id.as_bytes())
    }

    fn library_file(&self, id: &str) -> PathBuf {
        self.data.join(format!("{id}.db"))
    }

    fn library(&self) -> Result<Option<PathBuf>> {
        if let Ok(id) = fs::read_to_string(self.chosen()) {
            return Ok(Some(self.library_file(&id)));
        }
        let entries = fs::read_dir(&self.data)?.collect::<io::Result<Vec<_>>>()?;
        let is_library = |path: &PathBuf| {
            path.extension().is_some_and(|it| it == "db") && !path.ends_with("devices.db")
        };
        Ok(entries.iter().map(DirEntry::path).filter(is_library).min())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{collections::HashSet, sync::Barrier, thread};

    #[test]
    fn opens_the_same_library_as_the_same_device_again() {
        let folder = tempfile::tempdir().unwrap();
        let folders = Folders::inside(folder.path());
        drop(folders.open().unwrap());
        let path = folders.library().unwrap();
        let device = device_id(&folders.data).unwrap();

        drop(folders.open().unwrap());

        assert!(path.is_some());
        assert_eq!(folders.library().unwrap(), path);
        assert_eq!(device_id(&folders.data).unwrap(), device);
        let is_word = |it: char| it.is_ascii_alphanumeric() || it == '_';
        assert!(device.chars().all(is_word), "the folder sync needs this");
    }

    #[test]
    fn stays_with_the_library_it_joined() {
        let folder = tempfile::tempdir().unwrap();
        let folders = Folders::inside(folder.path());
        let old = folders.open().unwrap();
        // One before and one after the old one in the order of names.
        for id in ["0", "ffffffffffffffffffffffffffffffffffffffff"] {
            drop(folders.join(id, &old).unwrap());
            assert_eq!(folders.open().unwrap().id(), id);
        }
        assert!(folders.library_file(old.id()).exists());
    }

    #[test]
    fn first_starts_at_the_same_time_make_one_library() {
        let folder = tempfile::tempdir().unwrap();
        let folders = Folders::inside(folder.path());
        let start = Barrier::new(8);
        let open = || {
            start.wait();
            folders.open().unwrap().id().to_owned()
        };
        let ids: HashSet<_> = thread::scope(|scope| {
            let threads = [(); 8].map(|()| scope.spawn(open));
            threads.into_iter().map(|it| it.join().unwrap()).collect()
        });
        assert_eq!(ids.len(), 1);
    }
}
