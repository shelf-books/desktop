// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use crate::markup::Document;
use crate::{
    Book, Text, declared_encoding, decode, guess_encoding, no_pictures, section,
};
use anyhow::Result;

pub fn open(bytes: &[u8]) -> Result<Book> {
    let source = decode(bytes, |bytes| {
        declared_encoding(bytes).unwrap_or_else(|| guess_encoding(bytes))
    });
    let head = Document::read(source.split("<body").next().unwrap_or_default())?;
    let author = head.all("meta").find(|it| it.has("name", "author"));
    let language = head.all("html").find_map(|it| it.get("lang"));

    let sections = section::read_whole(&source, |_| None, |_, _| {})?;
    Ok(Book {
        title: head.text_of("title"),
        author: author
            .and_then(|it| it.get("content"))
            .unwrap_or_default()
            .into(),
        language: language.unwrap_or_default().into(),
        ..Book::new(Text::whole(sections, Vec::new(), no_pictures()))
    })
}
