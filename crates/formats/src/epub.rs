// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use crate::markup::{self, Element, Node, resolve, target};
use crate::section::{self, Builder, Kind, Section};
use crate::{Book, Chapter, MAX_FILE, Source, Text, decode, with_parts};
use anyhow::{Context, Result, ensure};
use encoding_rs::{Encoding, UTF_8};
use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read};
use std::ops::Range;
use std::sync::Arc;
use zip::ZipArchive;

const MAX_BOOK: u64 = 512 * 1024 * 1024;
const PICTURES: [&str; 7] = ["avif", "gif", "jpeg", "jpg", "png", "svg", "webp"];

pub(crate) struct Archive(ZipArchive<Cursor<Arc<[u8]>>>);

impl Archive {
    fn open(bytes: Vec<u8>) -> Result<Self> {
        let mut zip = ZipArchive::new(Cursor::new(bytes.into()))?;
        let mut size = 0u64;
        for index in 0..zip.len() {
            size = size.saturating_add(zip.by_index_raw(index)?.size());
        }
        ensure!(size <= MAX_BOOK, "The book is too large");
        Ok(Self(zip))
    }

    /// The size the archive claims. `bytes` never reads more than that.
    fn size(&self, path: &str) -> Option<u64> {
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

    fn text(&self, path: &str) -> Result<String> {
        Ok(decode(&self.bytes(path)?, |bytes| {
            declared_encoding(bytes).unwrap_or(UTF_8)
        }))
    }

    fn document(&self, path: &str) -> Result<Document> {
        Document::read(&self.text(path)?)
    }

    pub fn section(&self, path: &str, number: usize) -> Result<Section> {
        if is_picture(path) {
            let mut builder = Builder::default();
            builder.image(path.into(), String::new());
            return Ok(builder.finish(number).remove(0));
        }
        section::read(&self.text(path)?, path, number, |path| self.text(path).ok())
    }

    fn package_path(&self) -> Option<String> {
        let container = self.document("META-INF/container.xml").ok();
        let named = container
            .and_then(|it| Some(it.all("rootfile").next()?.get("full-path")?.into()));
        let mut names = self.0.file_names().flatten();
        named.or_else(|| names.find(|name| name.ends_with(".opf")).map(Into::into))
    }

    fn cover(&self, package: &Document, path: &str) -> Option<Vec<u8>> {
        let named = package.all("meta").find(|meta| meta.has("name", "cover"));
        let id = named.and_then(|meta| meta.get("content"));
        let item = package.all("item").find(|item| {
            item.has("properties", "cover-image")
                || (id.is_some() && item.get("id") == id)
        });
        let page = || package.all("reference").find(|it| it.has("type", "cover"));

        let cover = resolve(path, item.or_else(page)?.get("href")?);
        if is_picture(&cover) {
            return self.bytes(&cover).ok();
        }
        let blocks = self.section(&cover, 0).ok()?.blocks;
        blocks.iter().find_map(|block| match &block.kind {
            Kind::Image { path, .. } => self.bytes(path).ok(),
            _ => None,
        })
    }

    fn contents(&self, package: &Document, path: &str) -> Vec<Chapter> {
        let file = |found: Option<&Element>| {
            let path = resolve(path, found?.get("href")?);
            Some((self.document(&path).ok()?, path))
        };

        let nav = file(
            package
                .all("item")
                .find(|item| item.has("properties", "nav")),
        );
        let targets = nav
            .map(|(nav, path)| nav.nav_targets(&path))
            .unwrap_or_default();
        if !targets.is_empty() {
            return targets;
        }
        let mut items = package.all("item");
        let ncx = file(items.find(|it| it.has("media-type", "application/x-dtbncx+xml")));
        ncx.map(|(ncx, path)| ncx.ncx_targets(&path))
            .unwrap_or_default()
    }
}

pub fn open(bytes: Vec<u8>) -> Result<Book> {
    let archive = Archive::open(bytes)?;
    let path = archive
        .package_path()
        .context("The book has no package file")?;
    let package = archive.document(&path)?;

    let items: HashMap<_, _> = package
        .all("item")
        .filter_map(|item| Some((item.get("id")?, item)))
        .collect();
    let mut known = HashSet::new();
    let files: Vec<(String, u64)> = package
        .all("itemref")
        .filter_map(|entry| items.get(entry.get("idref")?)?.get("href"))
        .map(|link| resolve(&path, link))
        .filter(|path| known.insert(path.clone()))
        .filter_map(|path| archive.size(&path).map(|size| (path, size)))
        .collect();
    ensure!(!files.is_empty(), "The book has no text");

    let mut spine = package.all("spine");
    Ok(Book {
        title: package.text_of("title"),
        author: package.text_of("creator"),
        language: package.text_of("language"),
        isbn: package.isbn().unwrap_or_default(),
        cover: archive.cover(&package, &path),
        right_to_left: spine.any(|it| it.has("page-progression-direction", "rtl")),
        text: Text {
            sections: with_parts(files),
            contents: archive.contents(&package, &path),
            source: Source::Archive(archive),
        },
    })
}

fn declared_encoding(bytes: &[u8]) -> Option<&'static Encoding> {
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(1024)]);
    let (_, after) = head
        .split_once("encoding=")
        .or(head.split_once("charset="))?;
    let label = after.trim_start_matches(['"', '\'']);
    Encoding::for_label(
        label
            .split(['"', '\'', ' ', ';', '>', '?'])
            .next()?
            .as_bytes(),
    )
}

fn is_picture(path: &str) -> bool {
    let extension = path.rsplit('.').next().unwrap_or_default().to_lowercase();
    PICTURES.contains(&extension.as_str())
}

struct Item {
    element: Element,
    depth: usize,
    text: Range<usize>,
}

/// A small XML file: all elements in their order, and the text of all.
#[derive(Default)]
struct Document {
    items: Vec<Item>,
    text: String,
}

impl Document {
    fn read(source: &str) -> Result<Self> {
        let mut document = Self::default();
        let mut open = Vec::new();
        markup::read(source, |node| match node {
            Node::Open(element) => {
                let start = document.text.len();
                open.push(document.items.len());
                document.items.push(Item {
                    element,
                    depth: open.len(),
                    text: start..start,
                });
            }
            Node::Text(text) => document.text.push_str(text),
            Node::Close => {
                let item = open.pop().and_then(|index| document.items.get_mut(index));
                item.into_iter()
                    .for_each(|item| item.text.end = document.text.len());
            }
        })?;
        Ok(document)
    }

    fn all(&self, name: &str) -> impl Iterator<Item = &Element> {
        self.items
            .iter()
            .map(|item| &item.element)
            .filter(move |it| it.name == name)
    }

    fn text(&self, item: &Item) -> String {
        let words: Vec<_> = self.text[item.text.clone()].split_whitespace().collect();
        words.join(" ")
    }

    fn text_of(&self, name: &str) -> String {
        let item = self.items.iter().find(|item| item.element.name == name);
        item.map(|item| self.text(item)).unwrap_or_default()
    }

    fn isbn(&self) -> Option<String> {
        let mut items = self
            .items
            .iter()
            .filter(|item| item.element.name == "identifier");
        items.find_map(|item| {
            let scheme = item.element.get("scheme").unwrap_or_default();
            let text = format!("{scheme}{}", self.text(item)).to_uppercase();
            let text = text.replace(|it: char| !it.is_ascii_alphanumeric(), "");
            let is_named = text.contains("ISBN");
            let number = text.rsplit("ISBN").next()?;
            let is_number = number
                .trim_end_matches('X')
                .bytes()
                .all(|it| it.is_ascii_digit());
            let is_isbn = match number.len() {
                13 => number.starts_with("978") || number.starts_with("979"),
                10 => is_named,
                _ => false,
            };
            (is_number && is_isbn).then(|| number.into())
        })
    }

    /// The elements inside of the one at `index`.
    fn inside(&self, index: usize) -> &[Item] {
        let items = &self.items[index + 1..];
        let depth = self.items[index].depth;
        let end = items.iter().position(|item| item.depth <= depth);
        &items[..end.unwrap_or(items.len())]
    }

    fn nav_targets(&self, path: &str) -> Vec<Chapter> {
        let navs = || {
            self.items
                .iter()
                .enumerate()
                .filter(|(_, it)| it.element.name == "nav")
        };
        let toc = navs().find(|(_, item)| item.element.has("type", "toc"));
        let Some((index, nav)) = toc.or_else(|| navs().next()) else {
            return Vec::new();
        };

        let links = self.inside(index).iter().filter_map(|item| {
            let link = item
                .element
                .get("href")
                .filter(|_| item.element.name == "a")?;
            Some(Chapter {
                title: self.text(item),
                depth: (item.depth - nav.depth).saturating_sub(3) / 2,
                target: target(path, link),
            })
        });
        links.collect()
    }

    fn ncx_targets(&self, path: &str) -> Vec<Chapter> {
        let map = self
            .items
            .iter()
            .position(|item| item.element.name == "navmap");
        let Some(index) = map else { return Vec::new() };

        let mut title = String::new();
        let mut targets = Vec::new();
        for item in self.inside(index) {
            match item.element.name.as_str() {
                "text" => title = self.text(item),
                "content" => targets.push(Chapter {
                    title: title.clone(),
                    depth: (item.depth - self.items[index].depth).saturating_sub(2),
                    target: target(path, item.element.get("src").unwrap_or_default()),
                }),
                _ => {}
            }
        }
        targets
    }
}
