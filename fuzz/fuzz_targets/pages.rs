// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

#![no_main]

use formats::{Content, open, picture};
use libfuzzer_sys::fuzz_target;

const WIDTH: u32 = 100;
const PAGES: usize = 3;

fuzz_target!(|input: &[u8]| {
    if !input.starts_with(b"%PDF-") {
        let _ = picture(input, WIDTH);
        return;
    }
    let Ok(book) = open(input.into(), "book.pdf") else {
        return;
    };
    if let Content::Pages(pages) = book.content {
        for page in 0..pages.count().min(PAGES) {
            let _ = pages.text(page);
            let _ = pages.render(page, WIDTH);
        }
    }
});
