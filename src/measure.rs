// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use crate::books;
use crate::window::{Shelf, View};
use gpui::{Context, Window, px};
use std::time::{Duration, Instant};

const FRAMES: usize = 600;
const STEP: f32 = 97.0;

pub struct Measurement {
    started: Instant,
    last_frame: Option<Instant>,
    frames: Vec<Duration>,
}

impl Measurement {
    pub fn new(started: Instant) -> Self {
        Self {
            started,
            last_frame: None,
            frames: Vec::new(),
        }
    }
}

impl Shelf {
    /// Scrolls through covers, then the table, one step per frame, and prints the times.
    pub fn measure(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(measurement) = &mut self.measurement else {
            return;
        };
        let now = Instant::now();
        match measurement.last_frame.replace(now) {
            None => println!("first frame: {:?}", now - measurement.started),
            Some(last) => measurement.frames.push(now - last),
        }

        if measurement.frames.len() == FRAMES {
            report(self.view, std::mem::take(&mut measurement.frames));
            if self.view == View::Table {
                self.measure_search();
                return cx.quit();
            }
            self.show(View::Table, cx);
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
            let found = books::search(&self.books, query).len();
            println!("search {query:?}: {found} books in {:?}", start.elapsed());
        }
    }
}

fn report(view: View, mut frames: Vec<Duration>) {
    frames.sort();
    let at = |percent: usize| frames[(frames.len() - 1) * percent / 100];
    println!(
        "{view:?}: median {:?}, 99% {:?}, slowest {:?}",
        at(50),
        at(99),
        at(100)
    );
}
