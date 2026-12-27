// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

#![no_main]

use formats::open;
use libfuzzer_sys::fuzz_target;
use std::io::{Cursor, Write};
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

const FILES: [&str; 5] = [
    "META-INF/container.xml",
    "book.opf",
    "contents.xhtml",
    "text.xhtml",
    "style.css",
];

fuzz_target!(|input: &[u8]| {
    read(input.into(), "book.txt");
    read(archive(input), "book.epub");
});

// Random bytes hardly ever make a valid archive, so the files in it are the input.
fn archive(input: &[u8]) -> Vec<u8> {
    let options =
        SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, content) in FILES.iter().zip(input.split(|byte| *byte == b'~')) {
        zip.start_file(*name, options).unwrap();
        zip.write_all(content).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn read(bytes: Vec<u8>, name: &str) {
    let Ok(book) = open(bytes, name) else {
        return;
    };
    for chapter in &book.text.contents {
        book.text.follow(&chapter.target);
    }

    let sections = 0..book.text.sections.len();
    for section in sections.filter_map(|number| book.text.section(number).ok()) {
        for (number, block) in section.blocks.iter().enumerate() {
            let end = book.text.position(&section, number, block.text.len());
            book.text.find(&end);
        }
    }
}
