// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use crate::markup::{Document, Element};
use crate::section::{self, Builder};
use crate::{Book, Text};
use anyhow::{Context, Result};
use base64::{Engine, engine::general_purpose::STANDARD as BASE64};

/// Opens an FB2 book, which is one XML file with its pictures at the end.
pub fn open(source: &str) -> Result<Book> {
    let pictures_start = source.find("<binary").unwrap_or(source.len());
    let (text, pictures) = source.split_at(pictures_start);
    let (book, publisher) = text.split_once("</title-info>").unwrap_or((text, ""));
    let publisher = publisher.split("</description>").next().unwrap_or_default();
    let (book, publisher) = (Document::read(book)?, Document::read(publisher)?);
    let pictures = Document::read(pictures)?;

    let names = ["first-name", "middle-name", "last-name"].map(|it| book.text_of(it));
    let cover = book.all("image").find_map(|image| image.get("href"));
    let cover = cover.and_then(|path| picture(&pictures, path).ok());
    let sections = section::read_whole(text, |_| None, prepare)?;
    let pictures = Box::new(move |path: &str| picture(&pictures, path));
    Ok(Book {
        title: book.text_of("book-title"),
        author: names
            .join(" ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" "),
        language: book.text_of("lang"),
        isbn: publisher.text_of("isbn"),
        cover,
        ..Book::new(Text::whole(sections, Vec::new(), pictures))
    })
}

fn picture(pictures: &Document, path: &str) -> Result<Vec<u8>> {
    let id = path.trim_start_matches('#');
    let mut items = pictures.items.iter();
    let item = items
        .find(|item| item.element.get("id") == Some(id))
        .with_context(|| format!("No picture {path}"))?;
    Ok(BASE64.decode(pictures.text(item).replace(' ', ""))?)
}

fn prepare(builder: &Builder, element: &mut Element) {
    let is_in_title = builder.parent().starts_with('h');
    let name = match element.name.as_str() {
        "description" => "head",
        "title" => ["h1", "h2", "h3", "h4", "h5", "h6"][builder.count("section").min(5)],
        "p" if is_in_title => "br",
        "v" | "text-author" | "subtitle" | "date" => "p",
        "epigraph" | "cite" | "annotation" => "blockquote",
        "emphasis" => "em",
        "poem" | "stanza" => "div",
        "image" => {
            let path = element.get("href").unwrap_or_default();
            let path = path.trim_start_matches('#').to_string();
            element.set("src", path);
            "img"
        }
        _ => return,
    };
    element.name = name.into();
}
