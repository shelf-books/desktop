// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

#![no_main]

use formats::{Content, Text, open};
use libfuzzer_sys::fuzz_target;
use std::io::{Cursor, Write};
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

const EPUB: [&str; 5] = [
    "META-INF/container.xml",
    "book.opf",
    "contents.xhtml",
    "text.xhtml",
    "style.css",
];
const DOCX: [&str; 5] = [
    "word/document.xml",
    "word/styles.xml",
    "word/numbering.xml",
    "word/_rels/document.xml.rels",
    "word/footnotes.xml",
];

// The first letter chooses the format, so that every input tests one parser.
fuzz_target!(|input: &[u8]| {
    let (bytes, name) = match input.split_first() {
        Some((b'd', input)) => (archive(DOCX, input), "book.docx"),
        Some((b'e', input)) => (archive(EPUB, input), "book.epub"),
        Some((b'f', input)) => (input.into(), "book.fb2"),
        Some((b'h', input)) => (input.into(), "book.html"),
        Some((b'm', input)) => (database(input), "book.mobi"),
        Some((b't', input)) => (input.into(), "book.txt"),
        _ => return,
    };
    if let Ok(book) = open(bytes, name)
        && let Content::Text(text) = book.content
    {
        read(&text);
    }
});

fn parts(input: &[u8]) -> impl Iterator<Item = &[u8]> {
    input.split(|byte| *byte == b'~')
}

// Random bytes hardly ever make a valid archive, so the files in it are the input.
fn archive(names: [&str; 5], input: &[u8]) -> Vec<u8> {
    let options =
        SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, content) in names.iter().zip(parts(input)) {
        zip.start_file(*name, options).unwrap();
        zip.write_all(content).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn database(input: &[u8]) -> Vec<u8> {
    let records = || parts(input).take(usize::from(u16::MAX));
    let count = records().count();
    let mut bytes = vec![0; 60];
    bytes.extend(b"BOOKMOBI\0\0\0\0\0\0\0\0");
    bytes.extend((count as u16).to_be_bytes());

    let mut start = bytes.len() + count * 8;
    for record in records() {
        bytes.extend((start as u32).to_be_bytes());
        bytes.extend([0; 4]);
        start += record.len();
    }
    bytes.extend(records().flatten());
    bytes
}

fn read(text: &Text) {
    for chapter in &text.contents {
        text.follow(&chapter.target);
    }

    let sections = 0..text.sections.len();
    for section in sections.filter_map(|number| text.section(number).ok()) {
        for (number, block) in section.blocks.iter().enumerate() {
            let end = text.position(&section, number, block.text.len());
            text.find(&end);
            if let formats::Kind::Image { path, .. } = &block.kind {
                let _ = text.image(path);
            }
        }
    }
}
