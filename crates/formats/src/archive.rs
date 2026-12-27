// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use crate::markup::Document;
use crate::{MAX_FILE, Protected, decode_markup};
use anyhow::{Context, Result, ensure};
use std::borrow::Cow;
use std::io::{Cursor, Read};
use std::sync::Arc;
use zip::ZipArchive;

const MAX_BOOK: u64 = 512 * 1024 * 1024;

pub(crate) struct Archive(ZipArchive<Cursor<Arc<[u8]>>>);

impl Archive {
    pub fn open(bytes: Vec<u8>) -> Result<Self> {
        let mut zip = ZipArchive::new(Cursor::new(bytes.into()))?;
        let mut size = 0u64;
        for index in 0..zip.len() {
            let file = zip.by_index_raw(index)?;
            ensure!(!file.encrypted(), Protected);
            size = size.saturating_add(file.size());
        }
        ensure!(size <= MAX_BOOK, "The book is too large");
        Ok(Self(zip))
    }

    /// The size the archive claims. `bytes` never reads more than that.
    pub fn size(&self, path: &str) -> Option<u64> {
        self.0.clone().by_name(path).ok().map(|file| file.size())
    }

    pub fn bytes(&self, path: &str) -> Result<Vec<u8>> {
        let mut zip = self.0.clone();
        let file = zip
            .by_name(path)
            .with_context(|| format!("No file {path}"))?;
        let size = file.size();
        ensure!(size <= MAX_FILE, "{path} is too large");

        let mut bytes = Vec::new();
        file.take(size).read_to_end(&mut bytes)?;
        Ok(bytes)
    }

    pub fn text(&self, path: &str) -> Result<String> {
        Ok(decode_markup(&self.bytes(path)?))
    }

    pub fn document(&self, path: &str) -> Result<Document> {
        Document::read(&self.text(path)?)
    }

    pub fn names(&self) -> impl Iterator<Item = Cow<'_, str>> {
        self.0.file_names().flatten()
    }
}
