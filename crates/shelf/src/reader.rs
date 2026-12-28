// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

//! An open book: its pages, table of contents, highlights and bookmarks.

mod view;

use crate::{
    books::Picture,
    covers,
    field::{Field, FieldEvent},
    library_view::{Find, Leave, Librarian},
    pages::{
        Content, Look, PageStyle, Pages, Piece, SPACINGS, Spot, TYPEFACES, TextBook,
        Typesetter, WIDTHS,
    },
    texts::TEXTS,
    theme::{Colors, SERIF, Theme, icon, shadow},
};
use anyhow::{Context as _, Result};
use formats::{Block, Place, Position, Section, Style, Text};
use gpui::{
    AnyElement, App, Bounds, ClipboardItem, ClipboardKind, Context, CursorStyle, Div,
    Entity, EventEmitter, FocusHandle, Hsla, KeyBinding, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Role, ScrollEvent,
    SharedString, Size, Stateful, Subscription, Task, TextAlign, Window, actions, canvas,
    deferred, div, fill, point, prelude::*, px, rgb, size, uniform_list,
};
use jiff::Timestamp;
use library::{Change, Library, new_item};
use regex::{Regex, RegexBuilder};
use serde_json::{Map, Value, json};
use std::{
    collections::HashMap, fs, ops::Range, path::PathBuf, sync::Arc, time::Duration,
};
use unicode_segmentation::UnicodeSegmentation;

const PANEL_WIDTH: f32 = 320.0;
const HEAD: f32 = 64.0;
const FOOT: f32 = 56.0;
const MARGIN: f32 = 56.0;
const GUTTER: f32 = 72.0;
/// A page beside another one is at least this many `em` wide.
const NARROWEST: f32 = 23.0;
/// The part of the window at each side that turns the page.
const SIDE: f32 = 0.15;
const WHEEL_STEP: f32 = 40.0;
const SAVED_AFTER: Duration = Duration::from_secs(1);
const CONTROLS_SHOWN: Duration = Duration::from_secs(3);
const MOST_FOUND: usize = 300;
const EXCERPT: usize = 120;

/// As the app for Android calls and draws them.
const MARK_COLORS: [(&str, u32); 4] = [
    ("Yellow", 0xffd54f),
    ("Green", 0x81c784),
    ("Blue", 0x64b5f6),
    ("Pink", 0xf48fb1),
];

actions!(
    reader,
    [Contents, Marks, Bookmark, Larger, Smaller, GoBack, CopyText]
);

pub fn bind_keys(cx: &mut App) {
    let within = Some("Reader");
    cx.bind_keys([
        KeyBinding::new(secondary!("t"), Contents, within),
        KeyBinding::new(secondary!("m"), Marks, within),
        KeyBinding::new(secondary!("d"), Bookmark, within),
        KeyBinding::new(secondary!("+"), Larger, within),
        KeyBinding::new(secondary!("="), Larger, within),
        KeyBinding::new(secondary!("-"), Smaller, within),
        KeyBinding::new(secondary!("c"), CopyText, Some("Pages")),
        KeyBinding::new("alt-left", GoBack, within),
        KeyBinding::new("backspace", GoBack, Some("Pages")),
    ]);
}

pub enum ReaderEvent {
    Closed,
    /// Can be undone.
    Removed,
    Failed(anyhow::Error),
}

/// What the library knows about a book that is about to be opened.
pub struct Request {
    pub item: String,
    pub title: String,
    pub file: PathBuf,
    position: Option<Position>,
}

/// A book with its first pages.
pub struct Opened {
    typesetter: Typesetter,
    pages: Pages,
    place: Place,
    /// The section of each entry in the table of contents.
    chapters: Vec<Option<usize>>,
}

#[derive(Clone, Copy, PartialEq)]
enum Panel {
    Contents,
    Marks,
    Search,
}

/// A highlight or a bookmark.
#[derive(Clone)]
struct Mark {
    item: String,
    is_bookmark: bool,
    place: Place,
    /// The first letter after it, in the same section.
    end: Spot,
    text: String,
    note: String,
    color: usize,
}

struct Selection {
    /// The words where it starts and where it can be moved. The second can be before it.
    anchor: Range<Spot>,
    cursor: Range<Spot>,
    is_dragged: bool,
    /// The highlight that is selected as a whole.
    mark: Option<String>,
    has_note: bool,
}

struct Found {
    place: Place,
    end: usize,
    before: String,
    text: String,
    after: String,
}

pub struct Reader {
    librarian: Librarian,
    item: String,
    title: SharedString,
    look_file: PathBuf,
    typesetter: Typesetter,
    /// Those of the open section and of the ones beside it.
    pages: Arc<Pages>,
    next: Option<Arc<Pages>>,
    previous: Option<Arc<Pages>>,
    /// The first page in view.
    page: usize,
    /// Stays the same if only the pages get another size.
    place: Place,
    came_from: Vec<Place>,
    turned: u32,
    is_saved: bool,
    chapters: Vec<Option<usize>>,
    /// Where chapters start in the open section, None until that is known.
    starts: Option<Vec<(usize, Spot)>>,
    marks: Vec<Mark>,
    /// How often they were changed here.
    changes: usize,
    selection: Option<Selection>,
    /// A place that was searched for.
    hit: Option<(usize, Range<Spot>)>,
    pressed: Option<Point<Pixels>>,
    panel: Option<Panel>,
    is_look_open: bool,
    query: Entity<Field>,
    found: Vec<Found>,
    note: Entity<Field>,
    pictures: HashMap<String, (Size<Pixels>, Picture)>,
    pub focus: FocusHandle,
    are_controls_shown: bool,
    scrolled: f32,
    loading: Task<()>,
    preparing: Task<()>,
    locating: Task<()>,
    saving: Task<()>,
    marking: Task<()>,
    searching: Task<()>,
    hiding: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ReaderEvent> for Reader {}

impl Request {
    /// None if the file is not on this computer.
    pub fn new(library: &Library, item: String) -> Result<Option<Request>> {
        let Some(file) = library.file(&item)? else {
            return Ok(None);
        };
        let book = library.store.item(&item)?;
        let title = book.get("title").and_then(Value::as_str);
        let position = book.get("position").cloned().unwrap_or_default();
        Ok(Some(Request {
            title: title.unwrap_or_default().into(),
            file,
            // That of a PDF or comic is another one.
            position: serde_json::from_value(position).ok(),
            item,
        }))
    }

    /// Reads the book and lays out its first pages. Takes too long for the window.
    pub fn open(
        &self,
        typesetter: impl FnOnce(TextBook) -> Typesetter,
    ) -> Result<Opened> {
        let name = self.file.file_name().unwrap_or_default().to_string_lossy();
        let book = formats::open(fs::read(&self.file)?, &name)?;
        let typesetter = typesetter(TextBook::new(book)?);
        let text = &typesetter.book.text;
        let place = self.position.as_ref().map(|it| find(text, it));
        let mut place = place.unwrap_or_default();

        let pages = typesetter.next(place.section);
        let pages = pages.or_else(|| typesetter.previous(place.section));
        let pages = pages.context("The book has no text")?;
        if pages.section.number != place.section {
            place = pages.place(0);
        }
        Ok(Opened {
            chapters: sections_of_chapters(text),
            typesetter,
            pages,
            place,
        })
    }
}

fn sections_of_chapters(text: &Text) -> Vec<Option<usize>> {
    let section_of = |chapter: &formats::Chapter| {
        let path = chapter.target.split('#').next().unwrap_or_default();
        // All sections of a book that is one file have the same path.
        if path.is_empty() {
            return Some(text.follow(&chapter.target)?.section);
        }
        text.sections.iter().position(|it| it.path == path)
    };
    text.contents.iter().map(section_of).collect()
}

/// Where a position is. Android often knows only the share of the book before it.
fn find(text: &Text, position: &Position) -> Place {
    let has_only_part = position.quote.is_empty() && position.offset == 0;
    if !has_only_part {
        return text.find(position);
    }

    let number = text
        .sections
        .partition_point(|section| section.part.end <= position.part);
    let number = number.min(text.sections.len() - 1);
    let start = Place {
        section: number,
        ..Place::default()
    };
    let Ok(section) = text.section(number) else {
        return start;
    };
    let part = &text.sections[number].part;
    let share = (position.part - part.start) / (part.end - part.start);
    let length = section.blocks.iter().map(|it| it.text.len()).sum::<usize>();
    let mut left = (share.clamp(0.0, 1.0) * length as f64) as usize;
    for (block, Block { text, .. }) in section.blocks.iter().enumerate() {
        if left < text.len() {
            let byte = text.floor_char_boundary(left);
            return Place {
                block,
                byte,
                ..start
            };
        }
        left -= text.len();
    }
    start
}

impl PageStyle {
    /// As many pages as fit well into a window, at most two.
    pub fn new(window: Size<Pixels>, look: Look, theme: Theme) -> PageStyle {
        let [width, height] = [window.width, window.height].map(f32::from);
        let free = width - 2.0 * MARGIN;
        let half = (free - GUTTER) / 2.0;
        let is_double = half >= NARROWEST * look.size;
        let free = if is_double { half } else { free };
        let page_width = free.min(WIDTHS[look.width] * look.size).floor();
        PageStyle {
            look,
            theme,
            page: size(px(page_width), px((height - HEAD - FOOT).max(100.0))),
            columns: if is_double { 2 } else { 1 },
        }
    }
}

impl Pages {
    fn place(&self, page: usize) -> Place {
        let (block, byte) = self.start_of(page);
        Place {
            section: self.section.number,
            block,
            byte,
        }
    }

    /// The first of the pages that are beside each other.
    fn first_of(&self, page: usize) -> usize {
        page - page % self.style.columns
    }

    fn text(&self, range: &Range<Spot>) -> String {
        let blocks = self.section.blocks.iter().enumerate();
        let texts = blocks.filter_map(|(number, block)| {
            let range = part_of(range, number, 0..block.text.len());
            (!range.is_empty()).then(|| &block.text[range])
        });
        texts.collect::<Vec<_>>().join("\n")
    }

    /// The word at a place, or the first after it.
    fn word_at(&self, (block, byte): Spot) -> Option<Range<Spot>> {
        let blocks = self.section.blocks.iter().enumerate().skip(block);
        blocks.into_iter().find_map(|(number, it)| {
            let from = if number == block { byte } else { 0 };
            let mut words = it.text.unicode_word_indices();
            let (start, word) = words.find(|(start, word)| start + word.len() > from)?;
            Some((number, start)..(number, start + word.len()))
        })
    }

    fn word_before(&self, (block, byte): Spot) -> Option<Range<Spot>> {
        let blocks = self.section.blocks.iter().enumerate().take(block + 1).rev();
        blocks.into_iter().find_map(|(number, it)| {
            let to = if number == block { byte } else { it.text.len() };
            let (start, word) = it.text[..to].unicode_word_indices().next_back()?;
            Some((number, start)..(number, start + word.len()))
        })
    }

    fn link_at(&self, (block, byte): Spot) -> Option<Arc<str>> {
        let spans = self.section.blocks.get(block)?.spans.iter();
        let mut spans = spans.filter(|span| span.range.contains(&byte));
        spans.find_map(|span| match &span.style {
            Style::Link(target) => Some(target.clone()),
            _ => None,
        })
    }
}

/// The part of a line or block that is between two places.
fn part_of(range: &Range<Spot>, block: usize, bytes: Range<usize>) -> Range<usize> {
    let limit = |(at, byte): Spot| match at.cmp(&block) {
        std::cmp::Ordering::Less => bytes.start,
        std::cmp::Ordering::Equal => byte.clamp(bytes.start, bytes.end),
        std::cmp::Ordering::Greater => bytes.end,
    };
    limit(range.start)..limit(range.end)
}

impl Selection {
    fn new(word: Range<Spot>) -> Self {
        Self {
            anchor: word.clone(),
            cursor: word,
            is_dragged: false,
            mark: None,
            has_note: false,
        }
    }

    fn range(&self) -> Range<Spot> {
        self.anchor.start.min(self.cursor.start)..self.anchor.end.max(self.cursor.end)
    }
}

impl Mark {
    /// Finds the place of a mark. Highlights from Android have no `end`, so for all of
    /// them it is as far away as their text is long.
    fn new(text: &Text, item: String, fields: &Map<String, Value>) -> Option<Mark> {
        let is_bookmark = item.starts_with("bookmark:");
        let get = |name| fields.get(name).and_then(Value::as_str).unwrap_or_default();
        let position = if is_bookmark { "position" } else { "start" };
        let position = serde_json::from_value(fields.get(position)?.clone()).ok()?;
        let place = find(text, &position);
        let shown = get(if is_bookmark { "excerpt" } else { "text" });
        let section = text.section(place.section).ok()?;
        let color = MARK_COLORS
            .iter()
            .position(|(name, _)| *name == get("color"));
        Some(Mark {
            end: after(&section, (place.block, place.byte), shown),
            text: shown.into(),
            note: get("note").into(),
            color: color.unwrap_or(0),
            item,
            is_bookmark,
            place,
        })
    }

    fn start(&self) -> Spot {
        (self.place.block, self.place.byte)
    }
}

/// The place behind a text that starts at `start`. Spaces can be different.
fn after(section: &Section, start: Spot, text: &str) -> Spot {
    let mut letters = text.chars().filter(|it| !it.is_whitespace()).count();
    let mut end = start;
    let blocks = section.blocks.iter().enumerate().skip(start.0);
    for (number, block) in blocks {
        let from = if number == start.0 { start.1 } else { 0 };
        let rest = block.text.get(from..).unwrap_or_default().char_indices();
        for (byte, letter) in rest.filter(|(_, it)| !it.is_whitespace()) {
            if letters == 0 {
                return end;
            }
            letters -= 1;
            end = (number, from + byte + letter.len_utf8());
        }
    }
    end
}

/// The start of a text, at most so long that it fits into a list.
fn excerpt(text: &str) -> String {
    let text: String = text.chars().take(EXCERPT).collect();
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn find_text(section: &Section, wanted: &Regex) -> Vec<Found> {
    let blocks = section.blocks.iter().enumerate();
    let found = blocks.flat_map(|(block, Block { text, .. })| {
        wanted.find_iter(text).map(move |found| {
            let before = text[..found.start()].char_indices().rev().take(24).last();
            let start = before.map_or(found.start(), |(start, _)| start);
            // Not in the middle of a word.
            let cut = text[start..found.start()].find(' ').filter(|_| start > 0);
            let cut = cut.map_or(0, |space| space + 1);
            Found {
                place: Place {
                    section: section.number,
                    block,
                    byte: found.start(),
                },
                end: found.end(),
                before: text[start + cut..found.start()].into(),
                text: found.as_str().into(),
                after: text[found.end()..].chars().take(EXCERPT).collect(),
            }
        })
    });
    found.take(MOST_FOUND).collect()
}

/// The place of each chapter that starts in a section, by its number in the contents.
fn starts_in(
    text: &Text,
    chapters: &[Option<usize>],
    section: usize,
) -> Vec<(usize, Spot)> {
    let chapters = chapters.iter().enumerate();
    let chapters = chapters.filter(|(_, it)| **it == Some(section));
    let starts = chapters.filter_map(|(number, _)| {
        let place = text.follow(&text.contents[number].target)?;
        Some((number, (place.block, place.byte)))
    });
    starts.collect()
}

fn is_right_to_left(book: &TextBook) -> bool {
    let language = book.language.get(..2).unwrap_or_default().to_lowercase();
    match language.as_str() {
        "ar" | "fa" | "he" | "ur" | "yi" => true,
        // Only right if their lines run from top to bottom, but here they do not.
        "ja" | "zh" | "ko" => false,
        _ => book.right_to_left,
    }
}

impl Reader {
    pub fn new(
        request: Request,
        opened: Opened,
        librarian: Librarian,
        look_file: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let query = cx.new(|cx| {
            Field::new(TEXTS.search, TEXTS.search, Role::SearchInput, window, cx)
        });
        let note = cx.new(|cx| {
            let role = Role::MultilineTextInput;
            Field::new(TEXTS.note, TEXTS.add_note, role, window, cx)
        });
        let subscriptions = vec![
            cx.observe_window_bounds(window, Self::restyle),
            cx.observe_window_appearance(window, Self::restyle),
            cx.subscribe(&query, |reader, query, event, cx| {
                if matches!(event, FieldEvent::Changed) {
                    query.update(cx, |query, _| query.mark_saved());
                    reader.search(cx);
                }
            }),
            cx.subscribe(&note, |reader, _, event, cx| {
                if matches!(event, FieldEvent::Done) {
                    reader.save_note(cx);
                }
            }),
        ];
        let Opened {
            typesetter,
            pages,
            place,
            chapters,
        } = opened;
        let mut reader = Self {
            librarian,
            item: request.item,
            title: request.title.into(),
            look_file,
            typesetter,
            page: pages.first_of(pages.page_of((place.block, place.byte))),
            pages: Arc::new(pages),
            next: None,
            previous: None,
            place,
            came_from: Vec::new(),
            turned: 0,
            is_saved: true,
            chapters,
            starts: None,
            marks: Vec::new(),
            changes: 0,
            selection: None,
            hit: None,
            pressed: None,
            panel: None,
            is_look_open: false,
            query,
            found: Vec::new(),
            note,
            pictures: HashMap::new(),
            focus: cx.focus_handle().tab_stop(true),
            are_controls_shown: true,
            scrolled: 0.0,
            loading: Task::ready(()),
            preparing: Task::ready(()),
            locating: Task::ready(()),
            saving: Task::ready(()),
            marking: Task::ready(()),
            searching: Task::ready(()),
            hiding: Task::ready(()),
            _subscriptions: subscriptions,
        };
        window.focus(&reader.focus, cx);
        reader.prepare(cx);
        reader.load_marks(cx);
        reader.show_controls(cx);
        // The window can have another size since the book was asked for.
        reader.restyle(window, cx);
        reader
    }

    /// That of the pages in view, so all changes at the same moment.
    pub fn theme(&self) -> Theme {
        self.pages.style.theme
    }

    fn restyle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut area = window.viewport_size();
        area.width -= self.panel_width();
        let look = self.typesetter.style.look;
        let theme = look.colors.map_or(Theme::of(window, cx), Colors::theme);
        let style = PageStyle::new(area, look, theme);
        if style != self.typesetter.style {
            self.typesetter.style = style;
            self.lay_out_again(cx);
        }
    }

    fn change_look(&mut self, look: Look, window: &mut Window, cx: &mut Context<Self>) {
        self.typesetter.style.look = look.valid();
        self.lay_out_again(cx);
        self.restyle(window, cx);
        cx.notify();

        let (file, look) = (self.look_file.clone(), self.typesetter.style.look);
        let save = move |_: &mut Library| Ok(fs::write(file, json!(look).to_string())?);
        self.ask(cx, save, |_, (), _| ());
    }

    fn resize(&mut self, step: f32, window: &mut Window, cx: &mut Context<Self>) {
        let look = self.typesetter.style.look;
        let size = look.size + step;
        self.change_look(Look { size, ..look }, window, cx);
    }

    fn lay_out_again(&mut self, cx: &mut Context<Self>) {
        let place = self.place;
        self.load(cx, false, move |typesetter| {
            Some((place, typesetter.next(place.section)?))
        });
    }

    /// Lays out other pages in the background and then shows them.
    fn load(
        &mut self,
        cx: &mut Context<Self>,
        is_jump: bool,
        find: impl FnOnce(&Typesetter) -> Option<(Place, Pages)> + Send + 'static,
    ) {
        let typesetter = self.typesetter.clone();
        self.loading = cx.spawn(async move |reader, cx| {
            let found = cx.background_spawn(async move { find(&typesetter) }).await;
            reader
                .update(cx, |reader, cx| {
                    let Some((place, pages)) = found else {
                        return;
                    };
                    if is_jump {
                        reader.came_from.push(reader.place);
                    }
                    reader.show(place, pages, cx);
                })
                .ok();
        });
    }

    /// Goes to a place and remembers this one for the way back.
    fn jump(
        &mut self,
        cx: &mut Context<Self>,
        find: impl FnOnce(&Text) -> Option<Place> + Send + 'static,
    ) {
        self.hit = None;
        self.load(cx, true, |typesetter| {
            let place = find(&typesetter.book.text)?;
            Some((place, typesetter.next(place.section)?))
        });
    }

    fn show(&mut self, place: Place, pages: Pages, cx: &mut Context<Self>) {
        if place != self.place {
            self.changed(cx);
        }
        if pages.section.number != self.pages.section.number {
            self.selection = None;
        }
        self.place = match pages.section.number == place.section {
            true => place,
            false => pages.place(0),
        };
        let page = pages.page_of((self.place.block, self.place.byte));
        self.page = pages.first_of(page);
        self.pages = Arc::new(pages);
        (self.next, self.previous) = (None, None);
        self.prepare(cx);
        cx.notify();
    }

    fn go_back(&mut self, _: &GoBack, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(place) = self.came_from.pop() {
            self.load(cx, false, move |typesetter| {
                Some((place, typesetter.next(place.section)?))
            });
        }
    }

    /// Lays out the sections beside the open one, so turning the page never waits.
    fn prepare(&mut self, cx: &mut Context<Self>) {
        let number = self.pages.section.number;
        let typesetter = self.typesetter.clone();
        let (has_next, has_previous) = (self.next.is_some(), self.previous.is_some());
        self.preparing = cx.spawn(async move |reader, cx| {
            let setter = typesetter.clone();
            let next =
                async move { (!has_next).then(|| setter.next(number + 1)).flatten() };
            let next = cx.background_spawn(next).await;
            let keep = |reader: &mut Reader, _: &mut Context<Reader>| {
                reader.next = next.map(Arc::new).or(reader.next.take());
            };
            reader.update(cx, keep).ok();

            let previous = async move {
                (!has_previous)
                    .then(|| typesetter.previous(number))
                    .flatten()
            };
            let previous = cx.background_spawn(previous).await;
            let keep = |reader: &mut Reader, _: &mut Context<Reader>| {
                reader.previous = previous.map(Arc::new).or(reader.previous.take());
            };
            reader.update(cx, keep).ok();
        });

        let (book, chapters) = (self.typesetter.book.clone(), self.chapters.clone());
        self.starts = None;
        self.locating = cx.spawn(async move |reader, cx| {
            let find = async move { starts_in(&book.text, &chapters, number) };
            let starts = cx.background_spawn(find).await;
            let keep = |reader: &mut Reader, cx: &mut Context<Reader>| {
                reader.starts = Some(starts);
                cx.notify();
            };
            reader.update(cx, keep).ok();
        });
    }

    fn turn(&mut self, is_forward: bool, cx: &mut Context<Self>) {
        self.close_selection(cx);
        let columns = self.pages.style.columns;
        let number = self.pages.section.number;
        if is_forward && self.page + columns < self.pages.pages.len() {
            self.page += columns;
        } else if !is_forward && self.page >= columns {
            self.page -= columns;
        } else if is_forward {
            let Some(next) = self.next.take() else {
                return self.load(cx, false, move |typesetter| {
                    let pages = typesetter.next(number + 1)?;
                    Some((pages.place(0), pages))
                });
            };
            self.previous = Some(std::mem::replace(&mut self.pages, next));
            self.page = 0;
            self.prepare(cx);
        } else {
            let Some(previous) = self.previous.take() else {
                return self.load(cx, false, move |typesetter| {
                    let pages = typesetter.previous(number)?;
                    let last = pages.first_of(pages.pages.len() - 1);
                    Some((pages.place(last), pages))
                });
            };
            self.page = previous.first_of(previous.pages.len() - 1);
            self.next = Some(std::mem::replace(&mut self.pages, previous));
            self.prepare(cx);
        }

        if is_forward {
            self.turned += columns as u32;
        }
        self.turned_to(self.page, cx);
    }

    fn turned_to(&mut self, page: usize, cx: &mut Context<Self>) {
        self.hit = None;
        self.page = self.pages.first_of(page);
        self.place = self.pages.place(self.page);
        if self.pages.style != self.typesetter.style {
            self.lay_out_again(cx);
        }
        self.changed(cx);
        cx.notify();
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.is_saved = false;
        self.saving = cx.spawn(async move |reader, cx| {
            cx.background_executor().timer(SAVED_AFTER).await;
            reader.update(cx, Self::save).ok();
        });
    }

    /// Records the position and the pages turned since the last time.
    pub fn save(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.is_saved, true) {
            return;
        }
        let (item, place) = (self.item.clone(), self.place);
        let turned = std::mem::take(&mut self.turned);
        let book = self.typesetter.book.clone();
        let save = move |library: &mut Library| {
            let section = book.text.section(place.section)?;
            let position = book.text.position(&section, place.block, place.byte);
            library.read_to(&item, json!(position), turned)
        };
        self.ask(cx, save, |_, (), _| ());
    }

    /// Saves what is not saved yet, because the book or the window closes.
    pub fn finish(&mut self, cx: &mut Context<Self>) {
        self.save_note(cx);
        self.save(cx);
    }

    /// Does something on the thread of the library and then something here.
    fn ask<T: Send + 'static>(
        &self,
        cx: &mut Context<Self>,
        work: impl FnOnce(&mut Library) -> Result<T> + Send + 'static,
        then: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        let answer = self.librarian.ask(work);
        cx.spawn(async move |reader, cx| {
            let answer = answer.await;
            reader
                .update(cx, |reader, cx| match answer {
                    Ok(answer) => then(reader, answer, cx),
                    Err(error) => cx.emit(ReaderEvent::Failed(error)),
                })
                .ok();
        })
        .detach();
    }

    pub fn load_marks(&mut self, cx: &mut Context<Self>) {
        let (item, changes) = (self.item.clone(), self.changes);
        let work = move |library: &mut Library| {
            let mut marks = library.marks("highlight", &item)?;
            marks.extend(library.marks("bookmark", &item)?);
            Ok(marks)
        };
        self.ask(cx, work, move |reader, marks, cx| {
            let book = reader.typesetter.book.clone();
            reader.marking = cx.spawn(async move |reader, cx| {
                let find = async move {
                    let marks = marks.into_iter();
                    let marks = marks.filter_map(|(item, fields)| {
                        Mark::new(&book.text, item, &fields)
                    });
                    marks.collect()
                };
                let marks = cx.background_spawn(find).await;
                let show = |reader: &mut Reader, cx: &mut Context<Reader>| {
                    if reader.changes == changes {
                        return reader.set_marks(marks, cx);
                    }
                    reader.load_marks(cx);
                };
                reader.update(cx, show).ok();
            });
        });
    }

    fn set_marks(&mut self, mut marks: Vec<Mark>, cx: &mut Context<Self>) {
        marks.sort_by_key(|mark| (mark.place.section, mark.start()));
        self.marks = marks;
        cx.notify();
    }

    fn change(&mut self, item: &str, set: Value, cx: &mut Context<Self>) {
        self.changes += 1;
        let change = Change {
            item: item.into(),
            set: set.as_object().cloned().unwrap_or_default(),
            time: None,
        };
        self.ask(cx, |library| library.change(vec![change]), |_, (), _| ());
    }

    /// Records a new highlight or bookmark and returns its item.
    fn add_mark(
        &mut self,
        kind: &str,
        range: Range<Spot>,
        color: usize,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let item = new_item(kind)
            .inspect_err(|error| cx.emit(ReaderEvent::Failed(anyhow::anyhow!("{error}"))))
            .ok()?;
        let is_bookmark = kind == "bookmark";
        let place = Place {
            section: self.pages.section.number,
            block: range.start.0,
            byte: range.start.1,
        };
        let text = self.pages.text(&range);
        let text = if is_bookmark { excerpt(&text) } else { text };

        let (book, pages) = (self.typesetter.book.clone(), self.pages.clone());
        let position =
            |(block, byte): Spot| json!(book.text.position(&pages.section, block, byte));
        let set = match is_bookmark {
            true => json!({
                "book": self.item,
                "position": position(range.start),
                "excerpt": text,
            }),
            false => json!({
                "book": self.item,
                "start": position(range.start),
                "end": position(range.end),
                "text": text,
                "color": MARK_COLORS[color].0,
                "chapter": self.chapter(range.start).unwrap_or_default(),
                "created": Timestamp::now().as_millisecond(),
            }),
        };
        self.change(&item, set, cx);

        let mut marks = std::mem::take(&mut self.marks);
        marks.push(Mark {
            item: item.clone(),
            is_bookmark,
            place,
            end: range.end,
            text,
            note: String::new(),
            color,
        });
        self.set_marks(marks, cx);
        Some(item)
    }

    fn remove_mark(&mut self, item: &str, cx: &mut Context<Self>) {
        self.selection = None;
        self.marks.retain(|mark| mark.item != item);
        self.change(item, json!({ "removed": true }), cx);
        cx.emit(ReaderEvent::Removed);
        cx.notify();
    }

    fn highlight(&mut self, color: usize, cx: &mut Context<Self>) {
        let Some(selection) = &self.selection else {
            return;
        };
        let known = selection.mark.clone();
        match self
            .marks
            .iter_mut()
            .find(|mark| Some(&mark.item) == known.as_ref())
        {
            Some(mark) => {
                mark.color = color;
                let item = mark.item.clone();
                self.change(&item, json!({ "color": MARK_COLORS[color].0 }), cx);
            }
            None => {
                let item = self.add_mark("highlight", selection.range(), color, cx);
                if let Some(selection) = &mut self.selection {
                    selection.mark = item;
                }
            }
        }
        cx.notify();
    }

    fn write_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.selection.as_ref().is_some_and(|it| it.mark.is_none()) {
            self.highlight(0, cx);
        }
        if let Some(selection) = &mut self.selection {
            selection.has_note = true;
            window.focus(&self.note.read(cx).focus.clone(), cx);
            cx.notify();
        }
    }

    fn save_note(&mut self, cx: &mut Context<Self>) {
        let note = self
            .note
            .read(cx)
            .unsaved()
            .map(|note| note.trim().to_owned());
        let item = self.selection.as_ref().and_then(|it| it.mark.clone());
        let (Some(note), Some(item)) = (note, item) else {
            return;
        };
        self.note.update(cx, |field, _| field.mark_saved());
        let set = json!({ "note": Some(&note).filter(|note| !note.is_empty()) });
        self.change(&item, set, cx);
        if let Some(mark) = self.marks.iter_mut().find(|mark| mark.item == item) {
            mark.note = note;
        }
        cx.notify();
    }

    fn select(&mut self, selection: Selection, cx: &mut Context<Self>) {
        let mark = self
            .marks
            .iter()
            .find(|it| Some(&it.item) == selection.mark.as_ref());
        let note = mark.map_or("", |mark| &mark.note).to_owned();
        self.note.update(cx, |field, cx| {
            field.clear(cx);
            field.update(&note, cx);
        });
        self.selection = Some(selection);
        cx.notify();
    }

    fn close_selection(&mut self, cx: &mut Context<Self>) {
        self.save_note(cx);
        if self.selection.take().is_some() {
            cx.notify();
        }
    }

    /// Selects by keyboard: the word beside the last one or the one in the next line.
    fn move_selection(&mut self, key: &str, is_longer: bool, cx: &mut Context<Self>) {
        let Some(selection) = &self.selection else {
            let start = self.pages.start_of(self.page);
            if let Some(word) = self.pages.word_at(start) {
                self.select(Selection::new(word), cx);
            }
            return;
        };

        let cursor = selection.cursor.clone();
        let is_right = (key == "right") != self.is_right_to_left_at(cursor.start);
        let word = match key {
            "up" | "down" => self.word_beside(&cursor, key == "down"),
            _ if is_right => self.pages.word_at(cursor.end),
            _ => self.pages.word_before(cursor.start),
        };
        let Some(word) = word else {
            return;
        };
        let anchor = match is_longer {
            true => selection.anchor.clone(),
            false => word.clone(),
        };
        let page = self.pages.first_of(self.pages.page_of(word.start));
        let selection = Selection {
            anchor,
            ..Selection::new(word)
        };
        self.select(selection, cx);
        if page != self.page {
            self.turned_to(page, cx);
        }
    }

    fn is_right_to_left_at(&self, (block, _): Spot) -> bool {
        let block = &self.pages.section.blocks[block];
        let direction = unicode_bidi::get_base_direction(block.text.as_str());
        let is_written = direction == unicode_bidi::Direction::Rtl;
        block.right_to_left.unwrap_or(is_written)
    }

    fn word_beside(&self, cursor: &Range<Spot>, is_below: bool) -> Option<Range<Spot>> {
        let page = self.pages.page_of(cursor.start);
        let (block, byte) = cursor.start;
        let mut pieces = self.pages.pages[page].iter();
        let piece = pieces.find(|it| it.block == block && it.range.contains(&byte))?;
        let left = piece.boxes(&(byte..cursor.end.1)).first()?.start;
        let step = if is_below { 1.5 } else { -0.5 };
        let beside = point(left, piece.bounds.top() + piece.bounds.size.height * step);
        self.pages.word_at(self.pages.spot_at(page, beside)?)
    }

    fn copy(&mut self, _: &CopyText, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(selection) = &self.selection {
            let text = self.pages.text(&selection.range()).replace('\u{ad}', "");
            let item = ClipboardItem::new_string(text);
            cx.write_clipboard(ClipboardKind::Standard, item);
            self.close_selection(cx);
        }
    }

    fn follow(&mut self, target: Arc<str>, cx: &mut Context<Self>) {
        let is_outside = ["http:", "https:", "mailto:"];
        if is_outside.iter().any(|scheme| target.starts_with(scheme)) {
            return cx.open_url(&target);
        }
        self.jump(cx, move |text| text.follow(&target));
    }

    /// The bookmark on the pages in view.
    fn bookmark(&self) -> Option<&Mark> {
        let end = self.page + self.pages.style.columns;
        self.marks.iter().find(|mark| {
            mark.is_bookmark
                && mark.place.section == self.pages.section.number
                && (self.page..end).contains(&self.pages.page_of(mark.start()))
        })
    }

    fn toggle_bookmark(
        &mut self,
        _: &Bookmark,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus, cx);
        if let Some(item) = self.bookmark().map(|mark| mark.item.clone()) {
            return self.remove_mark(&item, cx);
        }
        let start = self.pages.start_of(self.page);
        // More than one block, because the first can be only the number of a chapter.
        self.add_mark("bookmark", start..(start.0 + 5, 0), 0, cx);
    }

    fn search(&mut self, cx: &mut Context<Self>) {
        self.found.clear();
        cx.notify();
        let query = self.query.read(cx).text().trim().to_owned();
        let wanted = RegexBuilder::new(&regex::escape(&query))
            .case_insensitive(true)
            .build();
        let wanted = wanted.ok().filter(|_| !query.is_empty());
        let book = self.typesetter.book.clone();
        self.searching = cx.spawn(async move |reader, cx| {
            let Some(wanted) = wanted else {
                return;
            };
            // One section after the other, so another search ends this one.
            for number in 0..book.text.sections.len() {
                let (book, wanted) = (book.clone(), wanted.clone());
                let work = async move {
                    let section = book.text.section(number);
                    section.map_or(Vec::new(), |it| find_text(&it, &wanted))
                };
                let found = cx.background_spawn(work).await;
                let is_full = reader.update(cx, |reader, cx| {
                    if !found.is_empty() {
                        reader.found.extend(found);
                        cx.notify();
                    }
                    reader.found.len() >= MOST_FOUND
                });
                if is_full.unwrap_or(true) {
                    return;
                }
            }
        });
    }

    fn open_panel(
        &mut self,
        panel: Option<Panel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.is_look_open = false;
        self.panel = panel.filter(|_| self.panel != panel);
        let focus = match self.panel {
            Some(Panel::Search) => &self.query.read(cx).focus,
            _ => &self.focus,
        };
        window.focus(&focus.clone(), cx);
        self.restyle(window, cx);
        cx.notify();
    }

    fn leave(&mut self, _: &Leave, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_look_open {
            self.is_look_open = false;
        } else if self.selection.is_some() {
            self.close_selection(cx);
        } else if self.panel.is_some() {
            self.open_panel(None, window, cx);
        } else {
            cx.emit(ReaderEvent::Closed);
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Shows the buttons until the mouse rests.
    fn show_controls(&mut self, cx: &mut Context<Self>) {
        if !std::mem::replace(&mut self.are_controls_shown, true) {
            cx.notify();
        }
        self.hiding = cx.spawn(async move |reader, cx| {
            cx.background_executor().timer(CONTROLS_SHOWN).await;
            let hide = |reader: &mut Self, cx: &mut Context<Self>| {
                reader.are_controls_shown = false;
                cx.notify();
            };
            reader.update(cx, hide).ok();
        });
    }

    fn pressed(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.focus.is_focused(window) {
            return;
        }
        let modifiers = event.keystroke.modifiers;
        let key = event.keystroke.key.as_str();
        let is_arrow = ["left", "right", "up", "down"].contains(&key);
        cx.stop_propagation();
        if is_arrow && (modifiers.shift || modifiers.control) {
            return self.move_selection(key, modifiers.shift, cx);
        }
        let is_left_forward = is_right_to_left(&self.typesetter.book);
        match key {
            "left" => self.turn(is_left_forward, cx),
            "right" => self.turn(!is_left_forward, cx),
            "space" => self.turn(!modifiers.shift, cx),
            "down" | "pagedown" => self.turn(true, cx),
            "up" | "pageup" => self.turn(false, cx),
            "home" => self.turned_to(0, cx),
            "end" => self.turned_to(self.pages.pages.len() - 1, cx),
            "enter" => self.use_selection(cx),
            "delete" => {
                let mark = self.selection.as_ref().and_then(|it| it.mark.clone());
                if let Some(mark) = mark {
                    self.remove_mark(&mark, cx);
                }
            }
            _ => cx.propagate(),
        }
    }

    /// Follows a link that was selected by keyboard, else highlights the text.
    fn use_selection(&mut self, cx: &mut Context<Self>) {
        let Some(selection) = &self.selection else {
            return;
        };
        match self.pages.link_at(selection.cursor.start) {
            Some(target) => {
                self.close_selection(cx);
                self.follow(target, cx);
            }
            None => self.highlight(0, cx),
        }
    }

    fn panel_width(&self) -> Pixels {
        px(if self.panel.is_some() {
            PANEL_WIDTH
        } else {
            0.0
        })
    }

    /// The left edge of a page in the window.
    fn page_left(&self, page: usize, window: &Window) -> Pixels {
        let PageStyle {
            page: size,
            columns,
            ..
        } = self.pages.style;
        let panel = self.panel_width();
        let free = window.viewport_size().width - panel;
        // A single page of a title or a picture is in the middle.
        let is_alone = self.pages.pages.len() == 1;
        let columns = if is_alone { 1 } else { columns };
        let width = size.width * columns + px(GUTTER) * (columns - 1);
        let mut place = (page - self.page).min(columns - 1);
        if is_right_to_left(&self.typesetter.book) {
            place = columns - 1 - place;
        }
        panel + (free - width) / 2.0 + (size.width + px(GUTTER)) * place
    }

    fn pages_in_view(&self) -> Range<usize> {
        let end = self.page + self.pages.style.columns;
        self.page..end.min(self.pages.pages.len())
    }

    /// The nearest text and whether the point is on it.
    fn spot_at(&self, at: Point<Pixels>, window: &Window) -> Option<(Spot, bool)> {
        let width = self.pages.style.page.width;
        let distance = |page: &usize| {
            let middle = self.page_left(*page, window) + width / 2.0;
            f32::from((at.x - middle).abs())
        };
        let page = self
            .pages_in_view()
            .min_by(|one, other| distance(one).total_cmp(&distance(other)))?;
        let at = at - point(self.page_left(page, window), px(HEAD));
        let spot = self.pages.spot_at(page, at)?;
        let mut pieces = self.pages.pages[page].iter();
        Some((spot, pieces.any(|piece| piece.bounds.contains(&at))))
    }

    fn mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus, cx);
        self.is_look_open = false;
        let had_selection = self.selection.is_some();
        self.close_selection(cx);
        // A click that closes something does nothing else.
        self.pressed =
            (!had_selection || event.click_count == 2).then_some(event.position);
        let spot = self
            .spot_at(event.position, window)
            .filter(|(_, is_on)| *is_on);
        if let Some((spot, _)) = spot.filter(|_| event.click_count == 2) {
            self.pressed = None;
            if let Some(word) = self.pages.word_at(spot) {
                self.select(Selection::new(word), cx);
            }
        }
        cx.notify();
    }

    fn mouse_moved(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_controls(cx);
        if !event.dragging() {
            if let Some(selection) = &mut self.selection {
                selection.is_dragged = false;
            }
            return;
        }
        let is_dragged = self.selection.as_ref().is_some_and(|it| it.is_dragged);
        let start = self.pressed.filter(|start| {
            let distance = event.position - *start;
            is_dragged || distance.x.abs() + distance.y.abs() > px(5.0)
        });
        let Some(start) = start else {
            return;
        };
        let word = |at| self.pages.word_at(self.spot_at(at, window)?.0);
        let (Some(anchor), Some(cursor)) = (word(start), word(event.position)) else {
            return;
        };
        self.selection = Some(Selection {
            anchor,
            is_dragged: true,
            ..Selection::new(cursor)
        });
        cx.notify();
    }

    fn mouse_up(
        &mut self,
        event: &MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pressed = self.pressed.take();
        if let Some(mut selection) = self.selection.take() {
            selection.is_dragged = false;
            return self.select(selection, cx);
        }
        if pressed.is_none() {
            return;
        }

        let spot = self
            .spot_at(event.position, window)
            .filter(|(_, is_on)| *is_on);
        if let Some((spot, _)) = spot {
            if let Some(target) = self.pages.link_at(spot) {
                return self.follow(target, cx);
            }
            let mark = self
                .marks_in_view()
                .find(|it| (it.start()..it.end).contains(&spot));
            if let Some(mark) = mark {
                let selection = Selection {
                    mark: Some(mark.item.clone()),
                    has_note: !mark.note.is_empty(),
                    ..Selection::new(mark.start()..mark.end)
                };
                return self.select(selection, cx);
            }
        }

        let width = window.viewport_size().width;
        let is_left = event.position.x < self.panel_width() + width * SIDE;
        let is_right = event.position.x > width * (1.0 - SIDE);
        let is_left_forward = is_right_to_left(&self.typesetter.book);
        if is_left || is_right {
            self.turn(is_left == is_left_forward, cx);
        }
    }

    fn wheel(
        &mut self,
        event: &ScrollEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let delta = event.delta.pixel_delta(px(20.0), window.viewport_size());
        let delta = f32::from(delta.y) + f32::from(delta.x);
        // The other way counts from the start.
        if delta * self.scrolled < 0.0 {
            self.scrolled = 0.0;
        }
        self.scrolled += delta;
        if self.scrolled.abs() >= WHEEL_STEP {
            let is_forward = self.scrolled < 0.0;
            self.scrolled = 0.0;
            self.turn(is_forward, cx);
        }
    }

    /// The highlights of the open section.
    fn marks_in_view(&self) -> impl Iterator<Item = &Mark> {
        let number = self.pages.section.number;
        let marks = self.marks.iter();
        marks.filter(move |mark| !mark.is_bookmark && mark.place.section == number)
    }

    /// The number of the chapter in the contents.
    fn chapter_number(&self, spot: Spot) -> Option<usize> {
        let mut here = self.starts.as_ref()?.iter().rev();
        let here = here
            .find(|(_, start)| *start <= spot)
            .map(|(chapter, _)| *chapter);
        let section = self.pages.section.number;
        here.or_else(|| {
            let is_before = |it: &Option<usize>| it.is_some_and(|it| it < section);
            self.chapters.iter().rposition(is_before)
        })
    }

    fn chapter(&self, spot: Spot) -> Option<&str> {
        let chapter = self
            .typesetter
            .book
            .text
            .contents
            .get(self.chapter_number(spot)?);
        chapter.map(|chapter| chapter.title.as_str())
    }

    /// Decodes the pictures of the pages in view and the next ones, and forgets others.
    fn load_pictures(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let columns = self.pages.style.columns;
        let end = (self.page + 2 * columns).min(self.pages.pages.len());
        let pages = self.pages.pages[self.page..end].iter();
        let next = self
            .next
            .iter()
            .flat_map(|next| next.pages.iter().take(columns));
        let pieces = pages.chain(next).flatten();
        let needed = pieces.filter_map(|piece| match &piece.content {
            Content::Picture(path) => Some((path.clone(), piece.bounds.size)),
            _ => None,
        });
        let needed: HashMap<_, _> = needed.collect();

        let is_old =
            |path: &String, (size, _): &mut (_, _)| needed.get(path) != Some(size);
        for (_, (_, picture)) in self.pictures.extract_if(is_old) {
            if let Picture::Ready(picture) = picture {
                cx.drop_image(picture, Some(window));
            }
        }

        let scale = window.scale_factor();
        for (path, size) in needed {
            if self.pictures.contains_key(&path) {
                continue;
            }
            self.pictures.insert(path.clone(), (size, Picture::Loading));
            let Typesetter { book, svg, .. } = self.typesetter.clone();
            cx.spawn(async move |reader, cx| {
                let file = path.clone();
                let load = async move {
                    let pixels =
                        size.map(|side| (f32::from(side) * scale).round() as i32);
                    let bytes = book.text.image(&file)?;
                    covers::picture(&bytes, pixels.map(Into::into), &svg)
                };
                let picture = cx.background_spawn(load).await;
                let picture = picture.map_or(Picture::Missing, Picture::Ready);
                reader
                    .update(cx, |reader, cx| {
                        let known = reader.pictures.get_mut(&path);
                        if let Some(known) = known.filter(|(known, _)| *known == size) {
                            known.1 = picture;
                        }
                        cx.notify();
                    })
                    .ok();
            })
            .detach();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{folders::Folders, theme::load_book_fonts};
    use gpui::{TestAppContext, VisualTestContext};
    use std::{thread, time::Instant};
    use tempfile::TempDir;

    const PARAGRAPHS: usize = 400;

    fn paragraph(number: usize) -> String {
        format!("This is sentence {number} of a story that has many of them.")
    }

    /// A window with a book the phone has already read. `marks` are its highlights.
    fn open(
        position: Value,
        marks: &[Value],
        cx: &mut TestAppContext,
    ) -> (TempDir, Entity<Reader>, VisualTestContext) {
        let folder = tempfile::tempdir().unwrap();
        let folders = Folders::inside(folder.path());
        let file = folder.path().join("story.txt");
        let story: Vec<_> = (0..PARAGRAPHS).map(paragraph).collect();
        fs::write(&file, story.join("\n\n")).unwrap();
        let mut library = folders.open().unwrap();
        let added = library.add(&[file], &|_, _, _| None).unwrap().remove(0);
        let item = added.unwrap();
        library.read_to(&item, position, 0).unwrap();
        let change = |(number, mark): (usize, &Value)| {
            let mut set = mark.as_object().unwrap().clone();
            set.insert("book".into(), json!(item));
            Change {
                item: format!("highlight:{number}"),
                set,
                time: None,
            }
        };
        let marks = marks.iter().enumerate().map(change).collect();
        library.change(marks).unwrap();
        let request = Request::new(&library, item).unwrap().unwrap();
        drop(library);

        cx.update(bind_keys);
        cx.executor().allow_parking();
        let (reader, cx) = cx.add_window_view(|window, cx| {
            let text_system = cx.text_system().clone();
            load_book_fonts(&text_system);
            let (theme, look) = (Theme::of(window, cx), Look::default());
            let opened = request.open(|book| Typesetter {
                book: Arc::new(book),
                text_system,
                svg: cx.svg_renderer(),
                style: PageStyle::new(window.viewport_size(), look, theme),
            });
            let librarian = Librarian::new(folders.clone());
            let look_file = folders.look();
            Reader::new(request, opened.unwrap(), librarian, look_file, window, cx)
        });
        cx.run_until_parked();
        (folder, reader, cx.clone())
    }

    fn wait(
        reader: &Entity<Reader>,
        cx: &mut VisualTestContext,
        is_done: impl Fn(&Reader) -> bool,
    ) {
        let start = Instant::now();
        while !reader.read_with(cx, |reader, _| is_done(reader)) {
            assert!(start.elapsed() < Duration::from_secs(9), "never happened");
            thread::sleep(Duration::from_millis(5));
            cx.run_until_parked();
        }
    }

    fn first_text(reader: &Reader) -> String {
        let start = reader.pages.start_of(reader.page);
        reader.pages.text(&(start..(start.0 + 1, 0)))
    }

    #[test]
    fn knows_the_sections_of_chapters_in_one_file() {
        let story = "<p>Once upon a time.</p>".repeat(4000);
        let chapters = ["One", "Two", "Three"].map(|it| format!("<h1>{it}</h1>{story}"));
        let book = formats::open(chapters.concat().into(), "story.html").unwrap();
        let text = TextBook::new(book).unwrap().text;
        let sections = sections_of_chapters(&text);
        assert_eq!(sections.len(), 3);
        for (section, title) in sections.iter().zip(["One", "Two", "Three"]) {
            let blocks = text.section(section.unwrap()).unwrap().blocks;
            assert!(blocks.iter().any(|block| block.text == title));
        }
    }

    #[gpui::test]
    fn starts_where_the_phone_stopped_if_only_the_share_is_known(
        cx: &mut TestAppContext,
    ) {
        let position = json!({ "offset": 0, "quote": "", "part": 0.5 });
        let (_folder, reader, cx) = open(position, &[], cx);
        let middle = paragraph(PARAGRAPHS / 2);
        reader.read_with(&cx, |reader, _| {
            let pages = reader
                .pages_in_view()
                .map(|page| reader.pages.start_of(page));
            let start = pages.min().unwrap();
            let shown = reader.pages.text(&(start..(start.0 + 40, 0)));
            assert!(shown.contains(&middle), "{shown}");
        });
    }

    #[gpui::test]
    fn shows_highlights_that_have_no_end(cx: &mut TestAppContext) {
        let text = "sentence 1 of a story";
        let mark = json!({
            "start": { "offset": 16, "quote": "sentence1ofastory", "part": 0.0 },
            "text": text,
            "color": "Blue",
        });
        let position = json!({ "offset": 0, "quote": "", "part": 0.0 });
        let (_folder, reader, mut cx) = open(position, &[mark], cx);
        wait(&reader, &mut cx, |reader| !reader.marks.is_empty());
        reader.read_with(&cx, |reader, _| {
            let mark = &reader.marks[0];
            assert_eq!(reader.pages.text(&(mark.start()..mark.end)), text);
            assert_eq!(MARK_COLORS[mark.color].0, "Blue");
        });
    }

    #[gpui::test]
    fn keeps_the_place_if_the_window_gets_another_size(cx: &mut TestAppContext) {
        let position = json!({ "offset": 0, "quote": "", "part": 0.3 });
        let (_folder, reader, mut cx) = open(position, &[], cx);
        cx.simulate_keystrokes("right");
        let (place, text) = reader.read_with(&cx, |it, _| (it.place, first_text(it)));
        let start = (place.block, place.byte);

        for (width, columns) in [(500.0, 1), (1500.0, 2)] {
            cx.simulate_resize(size(px(width), px(600.0)));
            wait(&reader, &mut cx, |it| it.pages.style.columns == columns);
            reader.read_with(&cx, |reader, _| {
                assert_eq!(reader.place, place);
                let page = reader.pages.page_of(start);
                assert!(reader.pages_in_view().contains(&page));
            });
        }
        assert!(text.starts_with("This is sentence"), "{text}");
    }

    #[gpui::test]
    fn removes_a_bookmark_and_brings_it_back(cx: &mut TestAppContext) {
        let position = json!({ "offset": 0, "quote": "", "part": 0.3 });
        let (_folder, reader, mut cx) = open(position, &[], cx);
        let cx = &mut cx;
        cx.simulate_keystrokes(secondary!("d"));
        assert!(reader.read_with(cx, |reader, _| reader.bookmark().is_some()));
        cx.simulate_keystrokes(secondary!("d"));
        assert!(reader.read_with(cx, |reader, _| reader.marks.is_empty()));

        reader.update(cx, |reader, cx| {
            reader.ask(cx, Library::undo, |reader, _, cx| reader.load_marks(cx));
        });
        wait(&reader, cx, |reader| reader.bookmark().is_some());
    }
}
