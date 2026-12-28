// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use crate::archive::Archive;
use crate::markup::{Document, Element, resolve, target};
use crate::section::{self, Builder, Kind, Section};
use crate::{Book, Chapter, Content, Protected, Source, Text, volume, with_parts};
use anyhow::{Context, Result, ensure};
use std::collections::{HashMap, HashSet};

const PICTURES: [&str; 7] = ["avif", "gif", "jpeg", "jpg", "png", "svg", "webp"];
/// Hides fonts, but the text of such a book is open.
const FONT_OBFUSCATION: [&str; 2] = [
    "http://www.idpf.org/2008/embedding",
    "http://ns.adobe.com/pdf/enc#RC",
];

impl Archive {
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
        named.or_else(|| {
            self.names()
                .find(|name| name.ends_with(".opf"))
                .map(Into::into)
        })
    }

    fn is_protected(&self) -> bool {
        self.document("META-INF/encryption.xml").is_ok_and(|it| {
            it.all("encryptionmethod")
                .filter_map(|method| method.get("algorithm"))
                .any(|algorithm| !FONT_OBFUSCATION.contains(&algorithm))
        })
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

pub fn open(archive: Archive) -> Result<Book> {
    ensure!(!archive.is_protected(), Protected);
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
        series: package.meta("calibre:series", "belongs-to-collection"),
        volume: volume(&package.meta("calibre:series_index", "group-position")),
        subjects: package.texts_of("subject"),
        cover: archive.cover(&package, &path),
        right_to_left: spine.any(|it| it.has("page-progression-direction", "rtl")),
        content: Content::Text(Text {
            sections: with_parts(files),
            contents: archive.contents(&package, &path),
            source: Source::Archive(archive),
        }),
    })
}

fn is_picture(path: &str) -> bool {
    let extension = path.rsplit('.').next().unwrap_or_default().to_lowercase();
    PICTURES.contains(&extension.as_str())
}

impl Document {
    /// Calibre and EPUB 3 have different names for the same.
    fn meta(&self, calibre: &str, property: &str) -> String {
        let of_calibre = self.all("meta").find(|meta| meta.has("name", calibre));
        if let Some(content) = of_calibre.and_then(|meta| meta.get("content")) {
            return content.into();
        }
        let mut items = self.items.iter();
        let item = items.find(|item| item.element.has("property", property));
        item.map(|item| self.text(item)).unwrap_or_default()
    }

    fn texts_of(&self, name: &str) -> Vec<String> {
        let items = self.items.iter().filter(|item| item.element.name == name);
        items.map(|item| self.text(item)).collect()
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
