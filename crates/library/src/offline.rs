// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

//! The whole catalogue on this computer, in a folder of its own.

use anyhow::{Context, Result, bail, ensure};
use reader::{
    Snapshot,
    books::{Books, FORMAT, INDEX, Index},
    edits::Overlay,
    open_crawl,
};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    ops::Range,
    path::Path,
    sync::Arc,
};

const BOOKS: &str = "catalogue-";
const CRAWL: &str = "crawl-";
const FACTS: &str = "facts.bin.000";
const EDITS: &str = "edits.jsonl";
/// Of all parts of the books but the last.
const PART: u64 = 256 * 1024 * 1024;

/// Small enough to continue soon after the connection was lost.
const PIECE: u64 = 8 * 1024 * 1024;

/// Loads a file of dl.shlf.bid, or a range of it.
pub(crate) type Load<'a> = &'a dyn Fn(&str, Option<Range<u64>>) -> Result<Vec<u8>>;

/// Is told how many bytes are there and how many there will be. An error stops it.
pub(crate) type Report<'a> = &'a dyn Fn(u64, u64) -> Result<()>;

#[derive(Deserialize)]
struct Crawl {
    release: String,
    files: Vec<Part>,
}

#[derive(Deserialize)]
struct Part {
    name: String,
    size: u64,
    sha256: String,
}

/// The newest complete catalogue. Deletes older ones.
pub(crate) fn open(folder: &Path) -> Option<Snapshot> {
    let books = newest(folder, BOOKS, |path| Books::open(path).ok())?;
    let crawl = newest(folder, CRAWL, |path| open_crawl(path).ok());
    let edits = fs::read_to_string(folder.join(EDITS)).unwrap_or_default();
    let edits = Arc::new(Overlay::read(&edits));
    Some(Snapshot::new(books.into(), crawl.map(Arc::new), edits))
}

fn newest<T>(folder: &Path, prefix: &str, open: fn(&Path) -> Option<T>) -> Option<T> {
    let entries = fs::read_dir(folder).ok()?.flatten();
    let mut names: Vec<_> = entries
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.starts_with(prefix))
        .collect();
    names.sort();
    while let Some(name) = names.pop() {
        let Some(opened) = open(&folder.join(name)) else {
            continue;
        };
        for old in names {
            // Windows only allows it once no other window uses the files.
            fs::remove_dir_all(folder.join(old)).ok();
        }
        return Some(opened);
    }
    None
}

/// Downloads the newest catalogue, or what is missing of it.
pub(crate) fn download(folder: &Path, load: Load, report: Report) -> Result<()> {
    let list = String::from_utf8(load("", None)?)?;
    let releases = list
        .split(['"', '/'])
        .filter(|name| name.starts_with(BOOKS));
    let release = releases.max().context("dl.shlf.bid has no catalogue")?;
    let index = load(&format!("{release}/{INDEX}"), None)?;
    let mut index: Index = serde_json::from_slice(&index)?;
    ensure!(index.format == FORMAT, "This catalogue needs a newer Shelf");
    let crawl = load("crawl/manifest.json", None)?;
    let crawl: Crawl = serde_json::from_slice(&crawl)?;
    ensure!(
        is_name(release) && is_name(&crawl.release),
        "Unexpected name"
    );

    let sizes = (0..index.size as u64).step_by(PART as usize);
    let sizes = sizes.map(|start| PART.min(index.size as u64 - start));
    let names = index.parts.iter().zip(&index.part_sha256);
    let books = names.zip(sizes).map(|((name, sha256), size)| Part {
        name: format!("{release}/{name}"),
        size,
        sha256: sha256.clone(),
    });
    let books: Vec<_> = books.collect();
    let facts = crawl.files.into_iter();
    let facts = facts.filter(|file| file.name.starts_with("facts.bin"));
    let facts = facts.map(|file| Part {
        name: format!("crawl/{}", file.name),
        ..file
    });
    let facts: Vec<_> = facts.collect();
    let facts_size: u64 = facts.iter().map(|part| part.size).sum();
    let all = facts_size + index.size as u64;

    // First what changes every day, as long as its list is right.
    let facts_folder = folder.join(&crawl.release);
    let facts_file = facts_folder.join(FACTS);
    if !facts_file.exists() {
        fs::create_dir_all(&facts_folder)?;
        let unfinished = facts_folder.join("unfinished");
        join(&unfinished, &facts, load, &|done| report(done, all))?;
        fs::rename(unfinished, facts_file)?;
    }
    fs::write(folder.join(EDITS), load("edits/edits.jsonl", None)?)?;

    let books_folder = folder.join(release);
    if books_folder.join(INDEX).exists() {
        return Ok(());
    }
    fs::create_dir_all(&books_folder)?;
    let report = |done| report(facts_size + done, all);
    join(&books_folder.join("books.bin"), &books, load, &report)?;
    // One file, because Windows cannot map several as one.
    index.parts = vec!["books.bin".into()];
    index.part_sha256.clear();
    fs::write(books_folder.join(INDEX), serde_json::to_vec(&index)?)?;
    Ok(())
}

/// The names become folders.
fn is_name(name: &str) -> bool {
    name.chars()
        .all(|it| it.is_ascii_alphanumeric() || it == '-')
}

/// Appends the parts to a file, which can already have some of them.
fn join(
    path: &Path,
    parts: &[Part],
    load: Load,
    report: &dyn Fn(u64) -> Result<()>,
) -> Result<()> {
    let options = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .clone();
    let mut file = options.open(path)?;
    let mut start = 0;
    for part in parts {
        // The last part that is there was maybe not checked yet.
        if file.metadata()?.len() <= start + part.size {
            append(&mut file, start, part, load, report)?;
        }
        start += part.size;
    }
    Ok(())
}

fn append(
    file: &mut File,
    start: u64,
    part: &Part,
    load: Load,
    report: &dyn Fn(u64) -> Result<()>,
) -> Result<()> {
    file.seek(SeekFrom::Start(start))?;
    let mut hasher = Sha256::new();
    for from in (0..part.size).step_by(PIECE as usize) {
        let to = part.size.min(from + PIECE);
        let mut piece = Vec::new();
        (&mut *file).take(to - from).read_to_end(&mut piece)?;
        if piece.len() as u64 != to - from {
            file.set_len(start + from)?;
            file.seek(SeekFrom::Start(start + from))?;
            piece = load(&part.name, Some(from..to))?;
            file.write_all(&piece)?;
        }
        hasher.update(&piece);
        report(start + to)?;
    }
    if hex::encode(hasher.finalize()) != part.sha256 {
        file.set_len(start)?;
        bail!("The download was damaged. Please try again");
    }
    Ok(file.sync_data()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use reader::views::Options;
    use serde_json::json;
    use std::{cell::Cell, collections::HashMap};

    const BOOKS_FILE: &[u8] = include_bytes!("../tests/catalogue/books.bin");

    fn part(name: &str, content: &[u8]) -> Part {
        let sha256 = hex::encode(Sha256::digest(content));
        let size = content.len() as u64;
        let name = name.into();
        Part { name, size, sha256 }
    }

    fn cut(content: &[u8], range: Option<Range<u64>>) -> Vec<u8> {
        let range = range.unwrap_or(0..content.len() as u64);
        content[range.start as usize..range.end as usize].to_vec()
    }

    #[test]
    fn continues_a_download_and_joins_its_parts() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("joined");
        let large = vec![7; PIECE as usize + 5];
        let parts = [part("large", &large), part("small", b"end")];
        let asked = Cell::new(0);
        let load = |name: &str, range| {
            asked.set(asked.get() + 1);
            ensure!(asked.get() != 2, "connection lost");
            let content = if name == "large" { &large } else { &b"end"[..] };
            Ok(cut(content, range))
        };

        assert!(join(&path, &parts, &load, &|_| Ok(())).is_err());
        assert_eq!(fs::metadata(&path).unwrap().len(), PIECE);
        let mut file = OpenOptions::new().append(true).open(&path).unwrap();
        file.write_all(b"cut").unwrap();
        join(&path, &parts, &load, &|_| Ok(())).unwrap();

        assert_eq!(asked.get(), 4, "the first piece is not loaded again");
        assert_eq!(fs::read(path).unwrap(), [&large, &b"end"[..]].concat());
    }

    #[test]
    fn throws_away_a_damaged_part() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("joined");
        let parts = [part("good", b"good"), part("bad", b"right")];
        let load =
            |name: &str, _| Ok(if name == "good" { "good" } else { "wrong" }.into());

        assert!(join(&path, &parts, &load, &|_| Ok(())).is_err());

        assert_eq!(fs::read(path).unwrap(), b"good");
    }

    fn files(release: &str) -> HashMap<String, Vec<u8>> {
        let books = part("books.bin.000", BOOKS_FILE);
        let index = json!({
            "format": FORMAT, "release": release, "size": books.size,
            "sha256": books.sha256, "parts": [books.name], "part_sha256": [books.sha256],
        });
        let crawl = json!({ "release": "crawl-1", "files": [
            { "name": FACTS, "size": 5, "sha256": part("", b"facts").sha256 },
        ]});
        let list = format!("<a href=\"catalogue-{release}/\">catalogue-{release}/</a>");
        let edits = concat!(
            r#"{"batch":"a","added":1,"kind":"work","id":1,"#,
            r#""field":"title","value":"Corrected"}"#,
        );
        [
            ("".into(), list.into()),
            (
                format!("catalogue-{release}/{INDEX}"),
                index.to_string().into(),
            ),
            (
                format!("catalogue-{release}/books.bin.000"),
                BOOKS_FILE.into(),
            ),
            ("crawl/manifest.json".into(), crawl.to_string().into()),
            (format!("crawl/{FACTS}"), b"facts".into()),
            (format!("edits/{EDITS}"), edits.into()),
        ]
        .into()
    }

    #[test]
    fn opens_what_it_downloaded_and_deletes_the_old_one() {
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path();
        for release in ["2026-11-05", "2026-12-05"] {
            let files = files(release);
            let load = |name: &str, range| Ok(cut(&files[name], range));
            download(folder, &load, &|done, all| {
                ensure!(done <= all);
                Ok(())
            })
            .unwrap();
            let opened = open(folder).unwrap();
            assert_eq!(opened.books.release, release);
            assert!(
                !opened
                    .search("", Options::default())
                    .unwrap()
                    .results
                    .is_empty()
            );
        }

        assert!(!folder.join("catalogue-2026-11-05").exists());
    }

    #[test]
    fn does_not_open_an_unfinished_download() {
        let folder = tempfile::tempdir().unwrap();
        let files = files("2026-11-05");
        let load = |name: &str, range| {
            ensure!(
                !name.ends_with("bin.000") || !name.starts_with(BOOKS),
                "lost"
            );
            Ok(cut(&files[name], range))
        };

        assert!(download(folder.path(), &load, &|_, _| Ok(())).is_err());

        assert!(open(folder.path()).is_none());
    }
}
