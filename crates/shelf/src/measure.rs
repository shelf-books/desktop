// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use crate::{books::Layout, folders::Folders, library_view::LibraryView};
use anyhow::Result;
use gpui::{Context, Window, px};
use image::{ImageFormat, Rgb, RgbImage};
use library::Change;
use serde_json::json;
use std::{
    env, fs,
    process::Command,
    time::{Duration, Instant},
};

const BOOKS: usize = 100_000;
const PICTURES: usize = 40;
const FRAMES: usize = 600;
const STEP: f32 = 97.0;

const FIRST: [&str; 10] = [
    "Silent", "Golden", "Lost", "Winter", "Paper", "Hidden", "Burning", "Blue", "Last",
    "Hollow",
];
const SECOND: [&str; 10] = [
    "Garden", "River", "Library", "Harbour", "Letters", "Forest", "Clock", "Island",
    "Mirror", "Orchard",
];
const NAMES: [&str; 6] = [
    "Ada Lindholm",
    "Jonas Weber",
    "Mina Sato",
    "Omar Haddad",
    "Clara Novak",
    "Luis Prado",
];

pub struct Measurement {
    started: Instant,
    last_frame: Option<Instant>,
    frames: Vec<Duration>,
    is_running: bool,
}

impl Measurement {
    pub fn new(started: Instant) -> Self {
        Self {
            started,
            last_frame: None,
            frames: Vec::new(),
            is_running: false,
        }
    }
}

/// Fills a temporary library and starts the app with it as a new process, so making the
/// books counts neither for the time nor for the memory.
pub fn with_invented_books() -> Result<()> {
    let folder = tempfile::tempdir()?;
    let mut library = Folders::inside(folder.path()).open()?;
    let pictures = library.picture_folder();
    fs::create_dir_all(pictures)?;
    for number in 0..PICTURES {
        invented_cover(number)
            .save_with_format(pictures.join(format!("{number:02}")), ImageFormat::Jpeg)?;
    }

    library.change((0..BOOKS).map(invented_book).collect())?;
    drop(library);
    let mut app = Command::new(env::current_exe()?);
    app.arg("--measure").arg(folder.path()).status()?;
    Ok(())
}

fn invented_book(number: usize) -> Change {
    let first = FIRST[number % FIRST.len()];
    let second = SECOND[number / FIRST.len() % SECOND.len()];
    let book = json!({
        "title": format!("{first} {second} {}", number + 1),
        "author": NAMES[number / 3 % NAMES.len()],
        "added": 1_700_000_000_000_u64 + number as u64 * 60_000,
        "cover": format!("{:02}", number % PICTURES),
        "series": format!("{first} Tales {}", number % 5_000),
        "volume": number % 9 + 1,
        "language": (["en", "de", "fr"][number % 3]),
        "rating": number % 6,
    });
    Change {
        // Not `work`, which would ask shlf.bid for covers.
        item: format!("book:{}", number + 1),
        set: book.as_object().cloned().unwrap_or_default(),
        time: None,
    }
}

fn invented_cover(number: usize) -> RgbImage {
    let shade = |channel: usize| (number * [37, 71, 113][channel] % 120 + 50) as u32;
    RgbImage::from_fn(800, 1200, |x, y| {
        Rgb([0, 1, 2].map(|channel| (shade(channel) + (x + y) / 25) as u8))
    })
}

impl LibraryView {
    /// Starts with the first frame that shows books.
    pub fn start_measuring(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let has_books = !self.shelf.books.is_empty();
        let measurement = self.measurement.as_mut();
        if let Some(it) = measurement.filter(|it| has_books && !it.is_running) {
            it.is_running = true;
            cx.on_next_frame(window, Self::measure);
        }
    }

    /// Scrolls through covers, then the table, one step per frame, and prints the times.
    fn measure(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(measurement) = &mut self.measurement else {
            return;
        };
        let now = Instant::now();
        match measurement.last_frame.replace(now) {
            None => println!("first frame: {:?}", now - measurement.started),
            Some(last) => measurement.frames.push(now - last),
        }

        if measurement.frames.len() == FRAMES {
            report(self.layout, std::mem::take(&mut measurement.frames));
            if self.layout == Layout::Table {
                self.measure_search();
                return cx.quit();
            }
            self.show_as(Layout::Table, cx);
        }

        let handle = self.scroll.0.borrow().base_handle.clone();
        let mut offset = handle.offset();
        offset.y -= px(STEP);
        handle.set_offset(offset);
        cx.notify();
        cx.on_next_frame(window, Self::measure);
    }

    fn measure_search(&self) {
        for query in ["s", "silent", "weber garden", "nothing like this"] {
            let start = Instant::now();
            let found = self.shelf.search(query).len();
            println!("search {query:?}: {found} books in {:?}", start.elapsed());
        }
    }
}

fn report(layout: Layout, mut frames: Vec<Duration>) {
    frames.sort();
    let at = |percent: usize| frames[(frames.len() - 1) * percent / 100];
    println!(
        "{layout:?}: median {:?}, 99% {:?}, slowest {:?}",
        at(50),
        at(99),
        at(100)
    );
}
