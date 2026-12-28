// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

//! How far a book is read and how long the rest takes. Its pages are numbered so that
//! they stay the same in every size of the window.

use super::*;
use serde::Serialize;

/// The letters of a page in a printed book. A page of a PDF or comic counts as many.
const PAGE: usize = 1500;
/// Letters a second. Slower is a break, faster is only turning pages.
const READING: Range<f64> = 2.5..300.0;
const KNOWN_AFTER: f64 = 5.0 * PAGE as f64;
/// In seconds, so that the pace follows the reader.
const REMEMBERED: f64 = 7200.0;

#[derive(Clone, Copy, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Pace {
    letters: f64,
    seconds: f64,
}

impl Pace {
    /// Learns from pages that were in view and returns whether they were read.
    fn learn(&mut self, letters: usize, time: Duration) -> bool {
        let (letters, seconds) = (letters as f64, time.as_secs_f64());
        if !READING.contains(&(letters / seconds)) {
            return false;
        }
        if self.seconds > REMEMBERED {
            self.letters /= 2.0;
            self.seconds /= 2.0;
        }
        self.letters += letters;
        self.seconds += seconds;
        true
    }

    /// None until enough was read to know.
    fn time_for(self, letters: usize) -> Option<String> {
        if self.letters < KNOWN_AFTER {
            return None;
        }
        let minutes = letters as f64 * self.seconds / self.letters / 60.0;
        let minutes = (minutes.round() as u64).max(1);
        let time = match (minutes / 60, minutes % 60) {
            (0, minutes) => format!("{minutes} min"),
            (hours, 0) => format!("{hours} h"),
            (hours, minutes) => format!("{hours} h {minutes} min"),
        };
        Some(TEXTS.time_left.replace("{}", &time))
    }
}

/// How many letters come before each section, and at the end those of the whole book.
fn count(book: &Book) -> Vec<usize> {
    let text = match &book.content {
        formats::Content::Text(text) => text,
        formats::Content::Pages(pages) => return vec![0, pages.count() * PAGE],
    };
    let mut total = 0;
    let sections = (0..text.sections.len()).map(|number| {
        let blocks = text.section(number).unwrap_or_default().blocks;
        total += blocks
            .iter()
            .map(|it| it.text.chars().count())
            .sum::<usize>();
        total
    });
    std::iter::once(0).chain(sections).collect()
}

fn place_of_page(book: &Book, letters: &[usize], page: usize) -> Option<Place> {
    let last = letters.last()?.saturating_sub(1);
    let wanted = page.saturating_sub(1).saturating_mul(PAGE).min(last);
    let Some(text) = text_of(book) else {
        return Some(Place {
            block: wanted / PAGE,
            ..Place::default()
        });
    };
    let section = letters.partition_point(|start| *start <= wanted) - 1;
    let mut left = wanted - letters[section];
    let blocks = text.section(section).ok()?.blocks.into_iter().enumerate();
    for (block, it) in blocks {
        if let Some((byte, _)) = it.text.char_indices().nth(left) {
            return Some(Place {
                section,
                block,
                byte,
            });
        }
        left -= it.text.chars().count();
    }
    None
}

impl Reader {
    pub(super) fn count_letters(&mut self, cx: &mut Context<Self>) {
        let book = self.typesetter.book.clone();
        self.counting = cx.spawn(async move |reader, cx| {
            let letters = cx.background_spawn(async move { count(&book) }).await;
            let keep = |reader: &mut Self, cx: &mut Context<Self>| {
                reader.letters = letters;
                cx.notify();
            };
            reader.update(cx, keep).ok();
        });

        if text_of(&self.typesetter.book).is_none() {
            return;
        }
        let file = self.pace_file();
        let read = move |_: &mut Library| {
            let pace = fs::read(file).unwrap_or_default();
            Ok(serde_json::from_slice(&pace).unwrap_or_default())
        };
        self.ask(cx, read, |reader, pace, cx| {
            reader.pace = pace;
            cx.notify();
        });
    }

    /// Only for text, because pages of PDFs and comics differ too much.
    pub(super) fn pace_file(&self) -> PathBuf {
        self.look_file.with_file_name("pace.json")
    }

    /// Learns how fast the pages in view were read. Returns whether they count as read,
    /// and not when someone only looks at another place.
    pub(super) fn leave_pages(&mut self) -> bool {
        let view = self.pages_in_view();
        let letters = match text_of(&self.typesetter.book) {
            Some(_) => {
                let text = self.pages.text(&self.pages.spots(&view));
                text.chars().count()
            }
            None => view.len() * PAGE,
        };
        if self.pace.learn(letters, self.shown_at.elapsed()) {
            self.reading_place = None;
        }
        self.reading_place.is_none()
    }

    /// How many letters of the book come before a place in the open section.
    fn letters_before(&self, (block, byte): Spot) -> Option<usize> {
        if text_of(&self.typesetter.book).is_none() {
            return Some(block * PAGE);
        }
        let start = self.letters.get(self.pages.section.number)?;
        let blocks = &self.pages.section.blocks;
        let before = blocks.iter().take(block);
        let before = before.map(|it| it.text.chars().count()).sum::<usize>();
        let part = blocks.get(block).and_then(|it| it.text.get(..byte));
        Some(start + before + part.map_or(0, |it| it.chars().count()))
    }

    fn here(&self) -> Option<usize> {
        self.letters_before((self.place.block, self.place.byte))
    }

    pub(super) fn time_left(&self) -> Option<String> {
        let left = self.letters.last()?.saturating_sub(self.here()?);
        self.pace.time_for(left)
    }

    pub(super) fn time_left_in_chapter(&self) -> Option<String> {
        let start = (self.place.block, self.place.byte);
        self.chapter_number(start)?;
        let starts = self.starts.as_ref()?.iter().map(|(_, start)| *start);
        let end = match starts.filter(|it| *it > start).min() {
            Some(next) => self.letters_before(next)?,
            None => {
                let sections = self.chapters.iter().flatten();
                let next = sections.filter(|it| **it > self.pages.section.number);
                *next
                    .min()
                    .map_or(self.letters.last(), |it| self.letters.get(*it))?
            }
        };
        self.pace.time_for(end.saturating_sub(self.here()?))
    }

    /// The numbers of the page and of the last one, if they are known already.
    pub(super) fn page_numbers(&self) -> Option<(usize, usize)> {
        let count = self.letters.last()?.div_ceil(PAGE).max(1);
        Some(((self.here()? / PAGE + 1).min(count), count))
    }

    pub(super) fn ask_for_page(
        &mut self,
        _: &GoToPage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let numbers = self.page_numbers().filter(|_| self.enlarged.is_none());
        let Some((page, _)) = numbers else {
            return;
        };
        self.is_look_open = false;
        self.is_asking_for_page = true;
        self.wanted_page.update(cx, |field, cx| {
            field.clear(cx);
            field.update(&page.to_string(), cx);
            field.select_all(cx);
        });
        window.focus(&self.wanted_page.read(cx).focus.clone(), cx);
        cx.notify();
    }

    pub(super) fn go_to_wanted_page(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let page = self.wanted_page.read(cx).text().trim().parse();
        self.is_asking_for_page = false;
        window.focus(&self.focus, cx);
        cx.notify();
        if let Ok(page) = page {
            let letters = self.letters.clone();
            self.jump(cx, move |book| place_of_page(book, &letters, page));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_the_time_left_only_from_pages_that_were_read() {
        let mut pace = Pace::default();
        assert!(!pace.learn(2 * PAGE, Duration::from_secs(1)));
        assert!(!pace.learn(2 * PAGE, Duration::from_secs(3600)));
        for _ in 0..2 {
            assert!(pace.learn(2 * PAGE, Duration::from_secs(120)));
        }
        assert_eq!(pace.time_for(60 * PAGE), None);
        assert!(pace.learn(2 * PAGE, Duration::from_secs(120)));
        let time = |pages| pace.time_for(pages * PAGE).unwrap();
        assert_eq!(time(0), TEXTS.time_left.replace("{}", "1 min"));
        assert_eq!(time(60), TEXTS.time_left.replace("{}", "1 h"));
        assert_eq!(time(125), TEXTS.time_left.replace("{}", "2 h 5 min"));
    }

    #[test]
    fn finds_every_page_of_a_book() {
        let story = "Ein Satz über Bücher. ".repeat(300);
        let story = format!("<h1>Eins</h1><p>{story}</p>").repeat(30);
        let book = formats::open(story.into(), "story.html").unwrap();
        let letters = count(&book);
        assert!(letters.len() > 3, "more than one section");
        let last = letters.last().unwrap().div_ceil(PAGE);
        let places = [0, 1, 2, last / 2, last, usize::MAX]
            .map(|page| place_of_page(&book, &letters, page).unwrap());
        assert_eq!(places[0], places[1]);
        let order = places.map(|it| (it.section, it.block, it.byte));
        assert!(order.is_sorted());
        assert_eq!(order[5].0, letters.len() - 2);
    }
}
