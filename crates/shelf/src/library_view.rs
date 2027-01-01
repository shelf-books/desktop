// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use crate::{
    books::{Layout, Picture},
    care::{CARE, Comparison, TWICE},
    catalogue::CATALOGUE,
    covers::Covers,
    details::{Details, LARGE_COVER_WIDTH},
    devices::{Devices, Link},
    field::{Field, FieldEvent},
    filters::{Menu, Menus},
    folders::Folders,
    groups::{Group, group},
    keeper::Keeper,
    measure::Measurement,
    notes::{NOTES, Notes},
    pages::{self, Look, PageStyle, Typesetter},
    places::{BACK_KEY, Back, PAGES, Visit, picture},
    reader::{Reader, ReaderEvent, Request},
    recommendations::{FOR_YOU, recommended},
    settings::{Left, OpenSettings, Settings, SettingsPage},
    several::{EditBook, OpenMenu, SelectAll, Several},
    sides::ToggleLeft,
    statistics::{STATISTICS, StatisticsPage},
    suggestions::Suggestions,
    texts::TEXTS,
    theme::{Colors, FONT, GAP, SERIF, Theme, icon, load_book_fonts, shadow},
};
use anyhow::{Result, anyhow};
use futures::{channel::oneshot, future::BoxFuture};
use gpui::{
    App, Context, Div, Entity, ExternalPaths, FocusHandle, KeyBinding, KeyDownEvent,
    ListAlignment, ListState, MouseButton, MouseDownEvent, NavigationDirection,
    PathPromptOptions, Pixels, Point, Role, ScrollStrategy, SharedString, Task,
    UniformListScrollHandle, Window, actions, div, prelude::*, px, relative,
};
use jiff::Timestamp;
use library::{
    Change, Entry, Kind, Library, Order, SETTLED, Shelf, Sort, View, find_books,
    is_unknown, matches, put_on,
};
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    ops::Range,
    path::PathBuf,
    sync::{Arc, mpsc},
    thread,
    time::Duration,
};

const LOADED_AT_ONCE: usize = 4;
const ADDED_AT_ONCE: usize = 20;
/// Until shlf.bid is asked. The downloaded catalogue is searched at every letter.
pub const TYPING_PAUSE: Duration = Duration::from_millis(250);
const SEARCHING_PAUSE: Duration = Duration::from_secs(5);
const MESSAGE_IS_SHOWN: Duration = Duration::from_secs(6);

actions!(shelf, [Next, Previous, Find, Add, Undo, Remove, Leave]);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("tab", Next, None),
        KeyBinding::new("shift-tab", Previous, None),
        KeyBinding::new(secondary!("f"), Find, None),
        KeyBinding::new(secondary!("o"), Add, None),
        KeyBinding::new(secondary!("z"), Undo, None),
        KeyBinding::new(secondary!(","), OpenSettings, None),
        KeyBinding::new(secondary!("b"), ToggleLeft, None),
        KeyBinding::new("escape", Leave, None),
        KeyBinding::new(BACK_KEY, Back, None),
        KeyBinding::new("delete", Remove, Some("Books")),
        KeyBinding::new(secondary!("a"), SelectAll, Some("Books")),
        KeyBinding::new("f2", EditBook, Some("Books")),
        KeyBinding::new("shift-f10", OpenMenu, Some("Books")),
        KeyBinding::new("menu", OpenMenu, Some("Books")),
    ]);
}

type Report<'a> = &'a dyn Fn(String);

type Job = Box<dyn FnOnce(Result<&mut Library>) + Send>;

/// The thread that has the library. It does one job after the other.
#[derive(Clone)]
pub struct Librarian(mpsc::Sender<Job>);

impl Librarian {
    /// `link` hears of every change, also of those another `Library` made meanwhile.
    pub fn new(folders: Folders, link: Link) -> Self {
        let (sender, jobs) = mpsc::channel::<Job>();
        thread::spawn(move || {
            let mut library = folders.open().map_err(|error| format!("{error:#}"));
            let mut known = None;
            for job in jobs {
                job(library.as_mut().map_err(|error| anyhow!(error.clone())));
                let have = library.as_ref().ok().and_then(|it| it.store.have().ok());
                if have != known {
                    known = have;
                    link.library_changed();
                }
            }
        });
        Self(sender)
    }

    /// The work is done, even if nobody waits for the answer.
    pub fn ask<T: Send + 'static, W>(
        &self,
        work: W,
    ) -> impl Future<Output = Result<T>> + use<T, W>
    where
        W: FnOnce(&mut Library) -> Result<T> + Send + 'static,
    {
        self.run(|library| work(library?))
    }

    /// Like `ask`, but also if the library could not be opened.
    pub fn run<T: Send + 'static, W>(
        &self,
        work: W,
    ) -> impl Future<Output = Result<T>> + use<T, W>
    where
        W: FnOnce(Result<&mut Library>) -> Result<T> + Send + 'static,
    {
        let (sender, answer) = oneshot::channel();
        let job: Job = Box::new(move |library| {
            sender.send(work(library)).ok();
        });
        self.0.send(job).ok();
        async { answer.await.unwrap_or_else(|error| Err(error.into())) }
    }

    /// Waits until everything is on disk, but not longer than `limit`.
    pub fn finish(&self, limit: Duration) {
        let (sender, done) = mpsc::channel::<()>();
        self.0.send(Box::new(move |_| drop(sender))).ok();
        done.recv_timeout(limit).ok();
    }
}

/// The library, which is read while the system opens the window.
pub struct Start {
    folders: Folders,
    link: Link,
    librarian: Librarian,
    read: BoxFuture<'static, Result<Read>>,
    settings: Settings,
    /// Added at once, and opened if it is only one.
    pub files: Vec<PathBuf>,
}

type Read = (Shelf, Vec<Place>, Vec<View>);

impl Start {
    pub fn new(folders: Folders) -> Start {
        let link = Link::default();
        let librarian = Librarian::new(folders.clone(), link.clone());
        let settings = Settings::read(&folders.settings());
        let sort = settings.left.sort;
        Start {
            read: Box::pin(librarian.ask(move |library| read(library, sort))),
            settings,
            files: Vec::new(),
            folders,
            link,
            librarian,
        }
    }
}

impl Start {
    pub fn left(&self) -> &Left {
        &self.settings.left
    }
}

fn read(library: &mut Library, sort: Sort) -> Result<Read> {
    let shelf = library.shelf(sort)?;
    let views = library.views()?;
    let places = places(&shelf, &views, library.lists()?);
    Ok((shelf, places, views))
}

/// A shelf or list in the sidebar.
#[derive(Clone)]
pub struct Place {
    /// See `Visit::place`.
    pub field: SharedString,
    pub name: SharedString,
    count: Option<usize>,
}

pub enum Message {
    Working(SharedString),
    /// Stays until it is closed.
    Failed(SharedString),
    Done(SharedString),
    /// The item of a book to read next.
    Open(String),
    Undoable(SharedString),
}

pub struct LibraryView {
    pub shelf: Arc<Shelf>,
    pub layout: Layout,
    pub scroll: UniformListScrollHandle,
    pub measurement: Option<Measurement>,
    pub folders: Folders,
    /// Those the app was started with, until it can add them.
    files: Vec<PathBuf>,
    pub librarian: Librarian,
    pub covers: Option<Arc<Covers>>,
    pub is_loaded: bool,
    pub sort: Sort,
    pub is_grouped: bool,
    pub places: Vec<Place>,
    pub views: Vec<View>,
    pub visit: Visit,
    /// Where `Back` goes, the last one first.
    pub earlier: Vec<Visit>,
    /// What the catalogue says about the author or series of this page.
    pub page: Value,
    pub is_biography_open: bool,
    /// Why books are suggested, by their items.
    pub reasons: HashMap<String, SharedString>,
    /// Of categories and tags the library does not have, by their places.
    pub names: HashMap<String, String>,
    pub menu: Menus,
    pub suggestions: Suggestions,
    /// Of the catalogue, see `library::Wanted`.
    pub catalogue_sort: &'static str,
    pub search: Entity<Field>,
    pub searching: Task<()>,
    /// What the library has now. `shelf` follows as soon as it is searched.
    pub newest: Arc<Shelf>,
    /// The books that match the search, by their place on the shelf.
    pub shown: Vec<usize>,
    /// Empty unless there are headings.
    pub groups: Vec<Group>,
    /// Scrolls covers under headings.
    pub uneven: ListState,
    /// All authors, series and so on, if the visit is a list of them.
    pub values: Vec<Entry>,
    pub notes: Notes,
    pub chosen: Option<String>,
    /// Where the chosen book is in `shown`.
    pub place: Option<usize>,
    /// Empty unless there are several.
    pub selected: HashSet<String>,
    /// Where a range of selected books starts.
    pub anchor: usize,
    pub several: Option<Several>,
    /// Where the chosen book is in the window.
    pub chosen_at: Point<Pixels>,
    pub details: Option<Details>,
    /// Whether the details have the whole middle.
    pub is_book_open: bool,
    pub compared: Option<Comparison>,
    /// A suggested book that is not in the library.
    pub offered: Option<(String, Map<String, Value>)>,
    /// Asks the catalogue about the books of the library.
    pub learning: Option<Task<()>>,
    pub learned: usize,
    pub books: FocusHandle,
    pub left: FocusHandle,
    pub pictures: HashMap<(Layout, String), Picture>,
    loading: usize,
    pub columns: usize,
    pub cover_width: f32,
    pub visible: Range<usize>,
    pub message: Option<Message>,
    hiding: Task<()>,
    pub settings: SettingsPage,
    pub statistics: StatisticsPage,
    pub keeper: Keeper,
    pub devices: Devices,
    pub reader: Option<Entity<Reader>>,
    opening: Task<()>,
    has_book_fonts: bool,
}

impl LibraryView {
    pub fn new(
        start: Start,
        measurement: Option<Measurement>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| {
            Field::new(TEXTS.search, TEXTS.search, Role::SearchInput, window, cx)
        });
        cx.subscribe_in(&search, window, Self::typed).detach();
        window.focus(&search.read(cx).focus.clone(), cx);
        cx.observe_window_appearance(window, |_, _, cx| cx.notify())
            .detach();

        let view = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            view.update(cx, |view, cx| view.finish(window, cx)).ok();
            true
        });

        cx.observe_window_activation(window, |view, window, cx| {
            if window.is_window_active() {
                view.sync_soon(window, cx);
            }
        })
        .detach();

        let Start {
            folders,
            link,
            librarian,
            read,
            settings,
            files,
        } = start;
        let left = settings.left.clone();
        let devices = Devices::new(link, window, cx);
        let mut view = Self {
            shelf: Arc::default(),
            layout: left.layout,
            scroll: UniformListScrollHandle::new(),
            measurement,
            librarian,
            covers: None,
            is_loaded: false,
            sort: left.sort,
            is_grouped: left.is_grouped,
            places: Vec::new(),
            views: Vec::new(),
            visit: left.visit,
            earlier: Vec::new(),
            page: Value::Null,
            is_biography_open: false,
            reasons: HashMap::new(),
            names: HashMap::new(),
            menu: Menus::new(window, cx),
            suggestions: Suggestions::default(),
            catalogue_sort: "",
            search,
            searching: Task::ready(()),
            newest: Arc::default(),
            shown: Vec::new(),
            groups: Vec::new(),
            uneven: ListState::new(0, ListAlignment::Top, px(200.0)),
            values: Vec::new(),
            notes: Notes::default(),
            chosen: None,
            place: None,
            selected: HashSet::new(),
            anchor: 0,
            several: None,
            chosen_at: Point::default(),
            details: None,
            is_book_open: false,
            compared: None,
            offered: None,
            learning: None,
            learned: 0,
            books: cx.focus_handle().tab_stop(true),
            left: cx.focus_handle(),
            pictures: HashMap::new(),
            loading: 0,
            columns: 1,
            cover_width: 0.0,
            visible: 0..0,
            message: None,
            hiding: Task::ready(()),
            settings: SettingsPage::open(settings, cx),
            statistics: StatisticsPage::new(window, cx),
            keeper: Keeper::default(),
            devices,
            reader: None,
            opening: Task::ready(()),
            has_book_fonts: false,
            folders,
            files,
        };
        let query = view.visit.query.clone();
        view.search
            .update(cx, |search, cx| search.update(&query, cx));
        view.after(read, window, cx, Self::show_library);
        view.open_covers(window, cx);
        view.sync_soon(window, cx);
        view.keep_soon(SETTLED, window, cx);
        view
    }

    pub fn new_librarian(&self) -> Librarian {
        Librarian::new(self.folders.clone(), self.devices.link.clone())
    }

    /// Does something with the library on its thread and then something here.
    pub fn ask<T: Send + 'static>(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
        work: impl FnOnce(&mut Library) -> Result<T> + Send + 'static,
        then: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
    ) {
        self.after(self.librarian.ask(work), window, cx, then);
    }

    pub fn after<T: 'static>(
        &self,
        answer: impl Future<Output = Result<T>> + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
    ) {
        cx.spawn_in(window, async move |view, cx| {
            let answer = answer.await;
            view.update_in(cx, |view, window, cx| match answer {
                Ok(answer) => then(view, answer, window, cx),
                Err(error) => view.fail(&error, cx),
            })
            .ok();
        })
        .detach();
    }

    pub fn fail(&mut self, error: &anyhow::Error, cx: &mut Context<Self>) {
        self.show_problem(format!("{}: {error:#}", TEXTS.failed), cx);
    }

    pub fn show_problem(
        &mut self,
        text: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        self.message = Some(Message::Failed(text.into()));
        cx.notify();
    }

    fn finish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.save_details(window, cx);
        self.remember_window(window, cx);
        self.reader
            .iter()
            .for_each(|reader| reader.update(cx, Reader::finish));
        self.librarian.finish(Duration::from_secs(10));
        self.sync_at_closing(window, cx);
        self.cancel_pairing(cx);
        self.devices.link.close();
    }

    /// Opens the chosen book. This view stays until its first pages are ready.
    pub fn read(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.chosen.clone() else {
            return;
        };
        self.save_details(window, cx);
        self.message = None;
        let work = move |library: &mut Library| Request::new(library, item);
        self.ask(window, cx, work, Self::open);
    }

    pub fn open(
        &mut self,
        request: Option<Request>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(request) = request else {
            return self.show_problem(TEXTS.file_missing, cx);
        };
        let needs_fonts = !std::mem::replace(&mut self.has_book_fonts, true);
        let (text_system, svg) = (cx.text_system().clone(), cx.svg_renderer());
        let (theme, area) = (Theme::of(window, cx), window.viewport_size());
        let look = self.folders.look();
        let look_file = look.clone();
        let work = async move {
            if needs_fonts {
                load_book_fonts(&text_system);
            }
            let look = fs::read(look).unwrap_or_default();
            let look = serde_json::from_slice::<Look>(&look).unwrap_or_default();
            let look = look.valid();
            let theme = look.colors.map_or(theme, Colors::theme);
            let opened = request.open(|book| Typesetter {
                style: PageStyle::new(area, look, theme, pages::shape(&book)),
                book: Arc::new(book),
                text_system,
                svg,
            });
            opened.map(|opened| (request, opened))
        };
        let work = cx.background_spawn(work);
        self.opening = cx.spawn_in(window, async move |view, cx| {
            let opened = work.await;
            view.update_in(cx, |view, window, cx| match opened {
                Ok((request, opened)) => {
                    let item = request.item.clone();
                    let start = move |library: &mut Library| library.start_reading(&item);
                    view.ask(window, cx, start, |view, (), window, cx| {
                        view.reload(window, cx);
                    });
                    let librarian = view.librarian.clone();
                    let reader = cx.new(|cx| {
                        Reader::new(request, opened, librarian, look_file, window, cx)
                    });
                    cx.subscribe_in(&reader, window, Self::reader_event)
                        .detach();
                    view.reader = Some(reader);
                    cx.notify();
                }
                Err(error) => {
                    let is_protected = error.is::<formats::Protected>();
                    let reason = match is_protected {
                        true => TEXTS.protected,
                        false => TEXTS.not_opened,
                    };
                    view.show_problem(reason, cx);
                }
            })
            .ok();
        });
    }

    fn reader_event(
        &mut self,
        reader: &Entity<Reader>,
        event: &ReaderEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            ReaderEvent::Closed => {
                reader.update(cx, Reader::finish);
                self.reader = None;
                window.focus(&self.books, cx);
                self.load_details(window, cx);
                self.sync_soon(window, cx);
                cx.notify();
            }
            ReaderEvent::Removed => self.show_removed(cx),
            ReaderEvent::Failed(error) => self.fail(error, cx),
        }
    }

    pub fn open_covers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let folders = self.folders.clone();
        let is_online = self.settings.is_online.clone();
        // On the thread of the library, so not both of them make a new one.
        self.ask(
            window,
            cx,
            move |_| Covers::open(&folders, is_online),
            |view, covers, window, cx| {
                view.covers = Some(Arc::new(covers));
                view.learned = 0;
                view.learn_about_books(window, cx);
                view.load_page(cx);
                let files = std::mem::take(&mut view.files);
                view.add(files, true, window, cx);
                cx.notify();
            },
        );
    }

    /// Reads all again after a change.
    pub fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let sort = self.sort;
        let work = move |library: &mut Library| read(library, sort);
        self.ask(window, cx, work, Self::show_library);
        self.load_details(window, cx);
    }

    fn show_library(
        &mut self,
        (shelf, places, views): Read,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.newest = Arc::new(shelf);
        let is_known = places.iter().any(|it| it.field == self.visit.place);
        if !is_known && self.visit.page().is_none() {
            self.visit = Visit::default();
        }
        let is_view = |view: &mut _| places.iter().any(|it| it.field == *view);
        self.visit.view = self.visit.view.take_if(is_view);
        (self.places, self.views) = (places, views);
        self.learn_about_books(window, cx);
        self.show_books(cx);
    }

    /// Searches in the background and then shows what was found.
    pub fn show_books(&mut self, cx: &mut Context<Self>) {
        if self.visit.place == NOTES {
            (self.shown, self.place) = (Vec::new(), None);
            return self.find_notes(cx);
        }
        if self.visit.is_statistics() {
            self.searching = self.load_statistics(cx);
            return;
        }
        let shelf = self.newest.clone();
        let query = self.search.read(cx).text().to_owned();
        let visit = self.visit.clone();
        let sort = self.catalogue_sort;
        let chosen = self.chosen.clone();
        let looked_for = chosen.clone();
        let covers = self.covers.clone();
        let asked = covers.clone().filter(|_| visit.is_catalogue());
        let is_slow = asked.as_ref().is_some_and(|it| !it.catalogue.is_offline());
        let librarian = self.librarian.clone();
        let is_grouped =
            self.is_grouped && !visit.is_catalogue() && !visit.has_own_order();
        let own_sort = self.sort;
        self.searching = cx.spawn(async move |view, cx| {
            if is_slow {
                cx.background_executor().timer(TYPING_PAUSE).await;
            }
            let own = match visit.is_for_you() {
                true => librarian.ask(|library| library.own_books()).await,
                false => Ok(Vec::new()),
            };
            let removed = match visit.is_removed() {
                true => {
                    let read =
                        move |library: &mut Library| library.removed_books(own_sort);
                    Some(librarian.ask(read).await)
                }
                false => None,
            };
            let search = async move {
                let found = match asked {
                    Some(covers) if visit.is_for_you() => match own {
                        Ok(own) => recommended(&covers, &own, &shelf, &query),
                        Err(error) => error.into(),
                    },
                    Some(covers) => visit.browse(&covers, &shelf, &query, sort),
                    None => match removed {
                        Some(Ok(removed)) => visit.find(removed.into(), &query),
                        Some(Err(error)) => error.into(),
                        None => visit.find(shelf, &query),
                    },
                };
                let books = &found.shelf.books;
                let is_chosen =
                    |&book: &usize| Some(&books[book].item) == looked_for.as_ref();
                let place = found.shown.iter().position(is_chosen);
                let shown = found.shown.iter().map(|&book| &books[book]);
                let groups = match is_grouped {
                    true => group(shown, own_sort.order),
                    false => Vec::new(),
                };
                (found, place, groups)
            };
            let (found, place, groups) = cx.background_spawn(search).await;
            view.update(cx, |view, cx| {
                (view.shelf, view.shown) = (found.shelf, found.shown);
                view.remember_names(&found.values);
                (view.values, view.place) = (found.values, place);
                view.groups = groups;
                view.renew_lines();
                view.keep_shown_selected(cx);
                view.reasons = found.reasons;
                view.is_loaded = true;
                if let Some(error) = found.error {
                    view.fail(&error, cx);
                }
                if view.chosen != chosen {
                    view.show_books(cx);
                }
                cx.notify();
            })
            .ok();

            // The next search stops this, so memory is only freed after the last one.
            cx.background_executor().timer(SEARCHING_PAUSE).await;
            if let Some(covers) = covers {
                cx.background_spawn(async move { covers.catalogue.rest() })
                    .await;
            }
        });
    }

    fn typed(
        &mut self,
        search: &Entity<Field>,
        event: &FieldEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(event, FieldEvent::Changed) {
            search.update(cx, |search, _| search.mark_saved());
            self.leave_statistics(cx);
            self.scroll_to_top();
            self.show_books(cx);
            self.suggest(cx);
        } else if search.read(cx).focus.is_focused(window) {
            self.take_suggestion(window, cx);
        }
    }

    pub fn show_as(&mut self, layout: Layout, cx: &mut Context<Self>) {
        self.layout = layout;
        self.renew_lines();
        self.scroll_to_place(ScrollStrategy::Top);
        cx.notify();
    }

    /// The same order again turns it around.
    pub fn sort_by(&mut self, order: Order, window: &mut Window, cx: &mut Context<Self>) {
        self.sort = Sort {
            order,
            is_reversed: self.sort.order == order && !self.sort.is_reversed,
        };
        self.reload(window, cx);
    }

    /// The chosen book is in another row after the number of columns changed.
    pub fn keep_chosen_visible(&self) {
        if self.place.is_some() {
            self.scroll_to_place(ScrollStrategy::Nearest);
        }
    }

    fn scroll_to_place(&self, strategy: ScrollStrategy) {
        let place = self.place.unwrap_or(0);
        self.scroll_to_line(self.line_of(place), strategy);
    }

    pub fn choose(&mut self, place: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(&book) = self.shown.get(place) else {
            return;
        };
        self.save_details(window, cx);
        self.forget_selected();
        (self.place, self.anchor) = (Some(place), place);
        self.chosen = Some(self.shelf.books[book].item.clone());
        self.scroll_to_place(ScrollStrategy::Nearest);
        self.load_details(window, cx);
        cx.notify();
    }

    /// Reads the chosen book, or shows all about it if it has no file.
    pub fn open_chosen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.visit.place == TWICE {
            return self.compare(window, cx);
        }
        let book = self.place.and_then(|place| self.shown.get(place));
        if book.is_some_and(|&book| self.shelf.books[book].has_file) {
            return self.read(window, cx);
        }
        self.open_book_page(book.is_some(), window, cx);
    }

    /// The focus must not stay on what is gone, or else no shortcut would work.
    pub fn open_book_page(
        &mut self,
        is_open: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.is_book_open = is_open;
        window.focus(&self.books, cx);
        cx.notify();
    }

    pub fn load_details(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.chosen.clone().filter(|_| self.several.is_none()) else {
            return;
        };
        let chosen = item.clone();
        let work = move |library: &mut Library| {
            // It can have become a part of another book, also on another device.
            let item = library.current(&item)?;
            let fields = library.store.item(&item)?;
            let files = library.other_files(&item)?;
            Ok((item, fields, files))
        };
        self.ask(window, cx, work, move |view, found, window, cx| {
            let (item, mut fields, other_files) = found;
            if view.chosen.as_ref() != Some(&chosen) || view.several.is_some() {
                return;
            }
            if item != chosen {
                view.chosen = Some(item.clone());
                view.show_books(cx);
            }
            let is_new = is_unknown(&fields);
            let shown = view
                .details
                .as_ref()
                .filter(|it| it.is_new && it.item == item);
            if is_new && shown.is_some() {
                return;
            }
            let is_removed = view.visit.is_removed() && fields.contains_key("title");
            if is_removed {
                fields.remove("removed");
            }
            let fields = match (is_new && !is_removed).then(|| view.found_fields(&item)) {
                Some(None) => return view.close_details(window, cx),
                Some(Some(found)) => found,
                None => fields,
            };
            let is_other = view.details.as_ref().is_none_or(|old| old.item != item);
            if is_other {
                // Those that lack something are corrected one after the other.
                let was_edited = view.details.as_ref().is_some_and(|it| it.is_edited);
                view.drop_details(cx);
                let mut details = Details::new(item, window, cx);
                details.is_edited = was_edited && view.visit.is_care() && !is_new;
                view.details = Some(details);
            }
            if let Some(details) = &mut view.details {
                details.is_new = is_new;
                details.is_removed = is_new && is_removed;
                details.other_files = other_files;
                let mut books = view.newest.books.iter();
                let book = books.find(|book| book.item == details.item);
                details.update(fields, book, cx);
            }
            if is_other {
                view.load_large_cover(window, cx);
                view.load_work(cx);
            }
            cx.notify();
        });
    }

    pub fn load_large_cover(&self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(covers), Some(details)) = (self.covers.clone(), &self.details) else {
            return;
        };
        let item = details.item.clone();
        let language = details.text("language").to_owned();
        let width = LARGE_COVER_WIDTH * window.scale_factor();
        cx.spawn(async move |view, cx| {
            let book = item.clone();
            let load = async move { covers.load(&book, &language, width).ok() };
            let cover = cx.background_spawn(load).await;
            view.update(cx, |view, cx| {
                let details = view.details.as_mut().filter(|it| it.item == item);
                if let Some(details) = details {
                    details.cover = cover.map_or(Picture::Missing, Picture::Ready);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Another device sent the cover or the file of this book.
    pub fn load_covers_again(
        &mut self,
        book: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_old = |(_, item): &(Layout, String), _: &mut _| item == book;
        for (_, picture) in self.pictures.extract_if(is_old) {
            if let Picture::Ready(cover) = picture {
                cx.drop_image(cover, Some(window));
            }
        }
        if self.details.as_ref().is_some_and(|it| it.item == book) {
            self.load_large_cover(window, cx);
        }
    }

    pub fn drop_details(&mut self, cx: &mut Context<Self>) {
        let cover = self.details.take().map(|details| details.cover);
        if let Some(Picture::Ready(cover)) = cover {
            cx.drop_image(cover, None);
        }
    }

    pub fn edit_details(
        &mut self,
        is_edited: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.save_details(window, cx);
        if let Some(details) = self.details.as_mut().filter(|it| !it.is_new) {
            details.is_edited = is_edited;
        }
        window.focus(&self.books, cx);
        cx.notify();
    }

    pub fn close_details(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.save_details(window, cx);
        self.drop_details(cx);
        self.is_book_open = false;
        self.forget_selected();
        (self.chosen, self.place) = (None, None);
        if !self.search.read(cx).focus.is_focused(window) {
            window.focus(&self.books, cx);
        }
        cx.notify();
    }

    pub fn save_details(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(details) = &self.details else {
            return;
        };
        let (typed, problem) = details.take_typed(cx);
        if !typed.is_empty() {
            self.change(typed.into(), window, cx);
        }
        if let Some(problem) = problem {
            self.show_problem(problem, cx);
        }
    }

    /// Changes fields of the selected books, or of the one whose details are shown.
    pub fn change(&mut self, set: Value, window: &mut Window, cx: &mut Context<Self>) {
        self.change_books(move |_| set.clone(), window, cx);
    }

    pub fn put_on(
        &mut self,
        shelf: &'static str,
        is_there: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let set = move |book: &Map<String, Value>| match is_there {
            true => json!({ "shelf": null }),
            false => put_on(book, shelf),
        };
        self.change_books(set, window, cx);
    }

    /// The books that a change is for.
    pub fn items(&self) -> Vec<String> {
        if self.several.is_some() {
            return self.selected.iter().cloned().collect();
        }
        self.chosen.iter().cloned().collect()
    }

    /// `set` makes the change of a book from its fields. All are one step for `undo`.
    pub fn change_books(
        &mut self,
        set: impl Fn(&Map<String, Value>) -> Value + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = self.items();
        let found = items.iter().map(|item| self.found_fields(item));
        let books: Vec<_> = items.iter().cloned().zip(found).collect();
        self.message = None;
        self.edit(window, cx, move |library| {
            let changes = books.into_iter().map(|(item, found)| {
                let known = library.store.item(&item)?;
                let found = found.filter(|_| is_unknown(&known));
                let fields = found.as_ref().unwrap_or(&known);
                let change = set(fields).as_object().cloned().unwrap_or_default();
                let mut set = Map::new();
                if let Some(found) = found {
                    let now = Timestamp::now().as_millisecond();
                    set = found;
                    set.insert("added".into(), now.into());
                    set.insert("removed".into(), Value::Null);
                    set.insert("dismissed".into(), Value::Null);
                } else if known.contains_key("removed") {
                    set.insert("removed".into(), Value::Null);
                }
                set.extend(change);
                let time = None;
                Ok(Change { item, set, time })
            });
            let changes = changes.collect::<Result<_>>()?;
            library.change(changes)
        });
        if items.len() > 1 {
            let text = format!("{} {}", items.len(), TEXTS.changed);
            self.show_for_a_moment(Message::Undoable(text.into()), cx);
        }
    }

    /// Whether the chosen books are in the library, so that they can be removed.
    pub fn has_own_chosen(&self) -> bool {
        // Those of the last book are shown until the new ones are read.
        let details = self.details.as_ref();
        match details.filter(|it| Some(&it.item) == self.chosen.as_ref()) {
            Some(details) => !details.is_new,
            None => !self.visit.is_catalogue() && !self.visit.is_removed(),
        }
    }

    /// Of the button that puts the chosen books into the library.
    pub fn add_label(&self) -> &'static str {
        match self.visit.is_removed() {
            true => TEXTS.bring_back,
            false => TEXTS.add_book,
        }
    }

    /// Removes the chosen books and goes to the one after a single one.
    pub fn remove(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.has_own_chosen() || self.items().is_empty() {
            return;
        }
        self.change(json!({ "removed": true }), window, cx);
        let is_single = self.several.is_none();
        let next = self.place.filter(|_| is_single).and_then(|place| {
            match place + 1 < self.shown.len() {
                true => Some(place + 1),
                false => place.checked_sub(1),
            }
        });
        match next {
            Some(next) => self.choose(next, window, cx),
            None => self.close_details(window, cx),
        }
        self.show_removed(cx);
    }

    fn show_removed(&mut self, cx: &mut Context<Self>) {
        self.show_for_a_moment(Message::Undoable(TEXTS.removed.into()), cx);
    }

    pub fn show_for_a_moment(&mut self, message: Message, cx: &mut Context<Self>) {
        cx.notify();
        self.message = Some(message);
        self.hiding = cx.spawn(async move |view, cx| {
            cx.background_executor().timer(MESSAGE_IS_SHOWN).await;
            view.update(cx, |view, cx| {
                let is_brief =
                    |it: &mut _| matches!(it, Message::Undoable(_) | Message::Done(_));
                view.message.take_if(is_brief);
                cx.notify();
            })
            .ok();
        });
    }

    fn undo(&mut self, _: &Undo, window: &mut Window, cx: &mut Context<Self>) {
        self.message = None;
        self.close_comparison(cx);
        self.save_details(window, cx);
        self.edit(window, cx, |library| library.undo().map(drop));
    }

    pub fn edit(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        work: impl FnOnce(&mut Library) -> Result<()> + Send + 'static,
    ) {
        self.ask(window, cx, work, |view, (), window, cx| {
            view.show_changes(window, cx);
            view.sync_soon(window, cx);
        });
    }

    pub fn ask_for_files(
        &mut self,
        _: &Add,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let files = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(TEXTS.add_books.into()),
        });
        let files = async { files.await.unwrap_or(Ok(None)) };
        self.after(files, window, cx, |view, files, window, cx| {
            view.add(files.unwrap_or_default(), false, window, cx);
        });
    }

    fn add(
        &mut self,
        paths: Vec<PathBuf>,
        is_opened: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if paths.is_empty() {
            return;
        }
        self.work(TEXTS.adding, window, cx, move |library, covers, report| {
            let files = find_books(&paths);
            let find = |isbn: &str, title: &str, author: &str| {
                covers.catalogue.find(isbn, title, author)
            };
            let (mut books, mut failed) = (Vec::new(), Vec::new());
            for (number, some) in files.chunks(ADDED_AT_ONCE).enumerate() {
                let added = library.add(some, &find)?.into_iter().zip(some);
                for (book, path) in added {
                    match book {
                        Ok(book) => books.push(book),
                        Err(_) => {
                            let name = path.file_name().unwrap_or_default();
                            failed.push(name.display().to_string());
                        }
                    }
                }
                let done = number * ADDED_AT_ONCE + some.len();
                report(format!("{done}/{}", files.len()));
            }
            if !failed.is_empty() {
                let message = format!("{}: {}", TEXTS.not_added, failed.join(", "));
                return Ok(Some(Message::Failed(message.into())));
            }
            let is_opened = is_opened && books.len() == 1;
            Ok(books.pop().filter(|_| is_opened).map(Message::Open))
        });
    }

    /// Does what can take minutes with a library of its own. All of it is one step for
    /// `undo`, also if it fails halfway. `work` gets a function that shows its progress.
    pub fn work(
        &mut self,
        label: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
        work: impl FnOnce(&mut Library, &Covers, Report) -> Result<Option<Message>>
        + Send
        + 'static,
    ) {
        let Some(covers) = self.covers.clone() else {
            return;
        };
        self.message = Some(Message::Working(label.into()));
        cx.notify();

        let folders = self.folders.clone();
        let (sender, mut progress) = futures::channel::mpsc::unbounded();
        let work = cx.background_spawn(async move {
            let mut library = folders.open()?;
            let report = |done| {
                sender.unbounded_send(done).ok();
            };
            let result = work(&mut library, &covers, &report);
            Ok((library, result))
        });
        cx.spawn_in(window, async move |view, cx| {
            while let Ok(done) = progress.recv().await {
                view.update_in(cx, |view, window, cx| {
                    let message = format!("{label}: {done}");
                    view.message = Some(Message::Working(message.into()));
                    view.reload(window, cx);
                })
                .ok();
            }
            let result = work.await;
            view.update_in(cx, |view, window, cx| match result {
                Ok((library, result)) => view.finish_work(library, result, window, cx),
                Err(error) => view.fail(&error, cx),
            })
            .ok();
        })
        .detach();
    }

    fn finish_work(
        &mut self,
        changed: Library,
        result: Result<Option<Message>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.message = None;
        let mut opened = None;
        match result {
            Ok(Some(Message::Open(book))) => opened = Some(book),
            Ok(Some(message @ Message::Done(_))) => self.show_for_a_moment(message, cx),
            Ok(message) => self.message = message,
            Err(error) => self.fail(&error, cx),
        }
        self.edit(window, cx, |library| {
            // This computer joined the library of another one meanwhile.
            if changed.id() != library.id() {
                library.take_over(&changed)?;
            }
            library.take_steps(changed);
            Ok(())
        });
        if let Some(book) = opened {
            self.open_book(book, Map::new(), window, cx);
            self.read(window, cx);
        }
        cx.notify();
    }

    fn leave(&mut self, _: &Leave, window: &mut Window, cx: &mut Context<Self>) {
        self.message = None;
        cx.notify();
        if self.cancel_pairing(cx) {
            return;
        }
        if self.settings.is_open {
            return self.close_settings(window, cx);
        }
        if self.close_choice(window, cx) {
            return;
        }
        if self.suggestions.is_open() {
            return self.suggestions.close();
        }
        if self.close_comparison(cx) {
            return;
        }
        if self.details.as_ref().is_some_and(|it| it.is_edited) {
            return self.edit_details(false, window, cx);
        }
        if self.is_book_open {
            self.is_book_open = false;
            return window.focus(&self.books, cx);
        }
        let is_searching = self.search.read(cx).focus.is_focused(window);
        match is_searching {
            true => self.search.update(cx, |search, cx| search.clear(cx)),
            false => self.close_details(window, cx),
        }
    }

    fn pressed(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_searching = self.search.read(cx).focus.is_focused(window);
        let key = event.keystroke.key.as_str();
        if is_searching && ["up", "down"].contains(&key) {
            let is_down = key == "down";
            if self.suggestions.is_open() && self.move_suggestion(is_down, cx) {
                return;
            }
            if is_down {
                window.focus(&self.books, cx);
                self.choose(self.place.unwrap_or(0), window, cx);
            }
            return;
        }
        let has_page = self.is_book_open || self.compared.is_some();
        if !self.books.is_focused(window) || has_page {
            return;
        }
        if !self.values.is_empty() {
            return self.index_pressed(event, cx);
        }
        if self.shown.is_empty() {
            return;
        }

        if key == "enter" {
            return self.open_chosen(window, cx);
        }

        let columns = match self.layout {
            Layout::Covers => self.columns,
            Layout::Table => 1,
        };
        let Some(step) = self.step(key, columns) else {
            return;
        };
        let last = self.shown.len() - 1;
        let next = match self.place {
            Some(place) if ["up", "down"].contains(&key) => {
                self.place_beside(place, key == "down")
            }
            Some(place) => place.saturating_add_signed(step),
            None => 0,
        };
        cx.stop_propagation();
        match event.keystroke.modifiers.shift {
            true => self.select_to(next.min(last), window, cx),
            false => self.choose(next.min(last), window, cx),
        }
    }

    /// Loads the covers of the screen and of one screen before and after it, a few at a
    /// time, and forgets all others.
    pub fn load_covers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(covers) = &self.covers else {
            return;
        };
        // Still those of the last search if this one found nothing.
        let end = self.visible.end.min(self.shown.len());
        let visible = self.visible.start.min(end)..end;
        let screen = visible.len();
        let end = (visible.end + screen).min(self.shown.len());
        let near = visible.start.saturating_sub(screen)..end;
        let layout = self.layout;
        let key =
            |place: usize| (layout, self.shelf.books[self.shown[place]].item.clone());

        let kept: HashSet<_> = near.clone().map(key).collect();
        let is_distant = |key: &(Layout, String), _: &mut _| !kept.contains(key);
        for (_, picture) in self.pictures.extract_if(is_distant) {
            if let Picture::Ready(cover) = picture {
                cx.drop_image(cover, Some(window));
            }
        }

        let free = LOADED_AT_ONCE.saturating_sub(self.loading);
        let missing = visible.chain(near).map(key);
        let missing = missing.filter(|key| !self.pictures.contains_key(key));
        let missing: HashSet<_> = missing.take(free).collect();
        let width = layout.cover_width() * window.scale_factor();
        for key in missing {
            let book = self.shelf.books.iter().find(|book| book.item == key.1);
            let language = book.map(|it| it.language.clone()).unwrap_or_default();
            self.loading += 1;
            self.pictures.insert(key.clone(), Picture::Loading);
            let covers = covers.clone();
            cx.spawn(async move |view, cx| {
                let book = key.1.clone();
                let load = async move { covers.load(&book, &language, width).ok() };
                let cover = cx.background_spawn(load).await;
                view.update(cx, |view, cx| {
                    view.loading -= 1;
                    if let Some(picture) = view.pictures.get_mut(&key) {
                        *picture = cover.map_or(Picture::Missing, Picture::Ready);
                    }
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
    }

    fn sidebar(
        &self,
        theme: Theme,
        width: f32,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let entries = self.places.iter().map(|place| {
            let Place { field, name, count } = place.clone();
            let shelves = TEXTS.shelves();
            let shelf = shelves.iter().find(|(shelf, ..)| field == *shelf);
            let picture = match shelf {
                Some((_, _, picture)) => picture,
                None if field.is_empty() => icon!("library"),
                None if field == CATALOGUE => icon!("search"),
                None if field == FOR_YOU => icon!("compass"),
                None if field == NOTES => icon!("notebook-pen"),
                None if field == STATISTICS => icon!("chart-column"),
                None if field.starts_with("view:") => icon!("list-filter"),
                None => match Visit::to(field.clone()).index() {
                    Some(kind) => picture(kind),
                    None => icon!("list"),
                },
            };
            let heading = match field.as_ref() {
                _ if self.first_list() == Some(&field) => Some(TEXTS.lists),
                "author" => Some(TEXTS.browse),
                _ => None,
            };
            let heading = heading.map(|text| {
                let heading = div().pt_5().pb_1().px(px(10.0)).text_xs();
                heading.text_color(theme.muted).child(text)
            });
            let open = self.visit.view.as_ref().unwrap_or(&self.visit.place);
            let is_open = field == *open && !self.settings.is_open;
            let color = if is_open { theme.accent } else { theme.muted };
            let count = count.map(|count| count.to_string());
            let label = match &count {
                Some(count) => format!("{name}, {count}"),
                None => name.to_string(),
            };
            let list = field.clone();
            let is_list = is_list(&field);
            let entry = theme
                .button(field.clone(), label, is_open)
                .when(is_list, |entry| {
                    entry.on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                            view.menu.list = list.clone();
                            view.open_menu_at(Menu::List, event.position, window, cx);
                        }),
                    )
                })
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.open_place(field.clone(), cx);
                }))
                .child(icon(picture, color))
                .child(div().flex_1().truncate().child(name))
                .child(div().text_xs().text_color(theme.muted).children(count));
            div().children(heading).child(entry)
        });
        let entries = div()
            .id("places")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .pt_5()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .children(entries);
        let is_open = self.settings.is_open;
        let settings = theme
            .icon_button("settings", TEXTS.settings, icon!("settings"), is_open)
            .on_click(cx.listener(|view, _, window, cx| {
                view.open_settings(&OpenSettings, window, cx);
            }));
        div()
            .id("sidebar")
            .role(Role::Navigation)
            .aria_label(TEXTS.shelf)
            .track_focus(&self.left)
            .w(px(width))
            .h_full()
            .flex_none()
            .px_3()
            .pb_3()
            .flex()
            .flex_col()
            .bg(theme.side)
            .child(entries)
            .child(div().pt_2().flex().child(settings))
    }

    fn first_list(&self) -> Option<&SharedString> {
        let mut fields = self.places.iter().map(|place| &place.field);
        fields.find(|field| is_list(field))
    }

    fn head(&self, theme: Theme, window: &Window, cx: &Context<Self>) -> Div {
        let add = theme.icon_button("add", TEXTS.add_books, icon!("plus"), false);
        let count = match self.visit.index() {
            _ if self.visit.place == NOTES => self.notes.count(),
            Some(_) => self.values.len(),
            None => self.shown.len(),
        };
        let has_count = !self.visit.is_catalogue() && !self.visit.is_statistics();
        let count = has_count.then(|| {
            let count = div().text_color(theme.muted).child(count.to_string());
            count.flex_none()
        });
        let name = div()
            .font_family(SERIF)
            .text_size(px(28.0))
            .line_height(px(36.0))
            .truncate()
            .child(self.place_name());
        let name = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_baseline()
            .gap_3()
            .child(name);
        let search = div()
            .relative()
            .w(relative(0.3))
            .min_w(px(120.0))
            .max_w(px(260.0))
            .mr_2()
            .child(self.search.clone())
            .children(self.suggestion_list(theme, window, cx));
        div()
            .flex()
            .items_center()
            .gap_1()
            .px(px(GAP))
            .pt_5()
            .pb_3()
            .child(self.left_button(theme, cx))
            .children(self.back_button(theme, cx))
            .child(name.children(count))
            .child(search)
            .child(add.on_click(cx.listener(|view, _, window, cx| {
                view.ask_for_files(&Add, window, cx);
            })))
    }

    fn content(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let theme = Theme::of(window, cx);
        if !self.is_loaded {
            return div();
        }
        if let Some(reader) = &self.reader {
            return div().size_full().child(reader.clone());
        }

        let (left, right) = self.side_widths(window);
        let sidebar = (left > 0.0).then(|| self.sidebar(theme, left, cx));
        let area = div().size_full().flex().children(sidebar);
        if self.settings.is_open {
            let area = area.child(self.settings_page(theme, window, cx));
            return self.with_edges(area, theme, window, cx);
        }

        let middle = div().flex_1().min_w_0().h_full().flex().flex_col();
        if let Some(compared) = &self.compared {
            let buttons = div().flex().px(px(GAP)).pt_5();
            let buttons = buttons.child(self.left_button(theme, cx));
            let buttons = buttons.children(self.back_button(theme, cx));
            let page = self.comparison(compared, theme, cx);
            let area = area.child(middle.child(buttons).child(page));
            return self.with_edges(area, theme, window, cx);
        }
        let facts = self.facts();
        if self.is_book_open
            && let Some(details) = &self.details
        {
            let buttons = div().flex().px(px(GAP)).pt_5();
            let buttons = buttons.child(self.left_button(theme, cx));
            let buttons = buttons.children(self.back_button(theme, cx));
            let buttons = buttons.child(div().flex_1());
            let buttons = buttons.child(details.menu(theme, true, cx));
            let page = details.page(&facts, &self.books, window, cx);
            let area = area.child(middle.child(buttons).child(page));
            return self.with_edges(area, theme, window, cx);
        }

        if self.visit.is_statistics() {
            let page = self.statistics_page(theme, window, cx);
            let middle = middle.child(self.head(theme, window, cx)).child(page);
            return self.with_edges(area.child(middle), theme, window, cx);
        }

        let books = match self.visit.index() {
            _ if self.visit.place == NOTES => self.note_list(theme, cx),
            Some(_) => self.index(window, cx),
            None => self.all_books(window, cx),
        };
        let details = match (&self.several, &self.details) {
            (Some(several), _) => Some(self.several_page(several, right, theme, cx)),
            (None, Some(it)) => Some(it.render(&facts, right, window, cx)),
            _ => None,
        };
        let is_list = self.visit.index().is_none() && self.visit.place != NOTES;
        let middle = middle
            .child(self.head(theme, window, cx))
            .children(self.page_head(theme, cx))
            .children(is_list.then(|| self.tool_row(theme, window, cx)))
            .child(books);
        let area = area.child(middle).children(details);
        self.with_edges(area, theme, window, cx)
    }

    /// Floats over the bottom edge.
    fn notice(&self, theme: Theme, cx: &Context<Self>) -> Option<Div> {
        let message = self.message.as_ref()?;
        let text = match message {
            Message::Working(text)
            | Message::Failed(text)
            | Message::Done(text)
            | Message::Undoable(text) => text.clone(),
            Message::Open(_) => return None,
        };
        let button = match message {
            Message::Working(_) | Message::Done(_) | Message::Open(_) => None,
            Message::Failed(_) => {
                let close = icon!("x");
                let close = theme.icon_button("close message", TEXTS.close, close, false);
                Some(close.on_click(cx.listener(|view, _, _, cx| {
                    view.message = None;
                    cx.notify();
                })))
            }
            Message::Undoable(_) => {
                let undo = theme.button("undo", TEXTS.undo, false).child(TEXTS.undo);
                let undo = undo.text_color(theme.accent);
                Some(undo.on_click(cx.listener(|view, _, window, cx| {
                    view.undo(&Undo, window, cx);
                })))
            }
        };
        let notice = div()
            .id("message")
            .role(Role::Status)
            .aria_label(text.clone())
            .occlude()
            .max_w(px(480.0))
            .min_h(px(44.0))
            .pl_4()
            .pr(px(if button.is_some() { 4.0 } else { 16.0 }))
            .py_1()
            .flex()
            .items_center()
            .gap_3()
            .rounded_lg()
            .bg(theme.side)
            .border_1()
            .border_color(theme.hairline())
            .shadow(shadow(8.0))
            .child(div().min_w_0().child(text))
            .children(button);
        let row = div().absolute().bottom(px(GAP)).w_full();
        Some(row.flex().justify_center().child(notice))
    }
}

impl Render for LibraryView {
    fn render(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.start_measuring(window, cx);
        if self.is_loaded && !std::mem::replace(&mut self.devices.has_started, true) {
            cx.on_next_frame(window, Self::open_devices);
        }
        let reader = self.reader.as_ref();
        let theme = reader.map_or(Theme::of(window, cx), |it| it.read(cx).theme());
        div()
            .size_full()
            .relative()
            .font_family(FONT)
            .text_sm()
            .line_height(px(20.0))
            .bg(theme.page)
            .text_color(theme.text)
            .on_action(cx.listener(|_, _: &Next, window, cx| window.focus_next(cx)))
            .on_action(cx.listener(|_, _: &Previous, window, cx| window.focus_prev(cx)))
            .on_action(cx.listener(|view, _: &Find, window, cx| {
                view.leave_settings(cx);
                window.focus(&view.search.read(cx).focus.clone(), cx);
            }))
            .on_action(
                cx.listener(|view, _: &Remove, window, cx| view.remove(window, cx)),
            )
            .on_action(cx.listener(Self::ask_for_files))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::leave))
            .on_action(cx.listener(Self::back))
            .on_action(cx.listener(Self::open_settings))
            .on_action(cx.listener(Self::toggle_left))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::open_menu_by_key))
            .on_action(cx.listener(|view, _: &EditBook, window, cx| {
                view.edit_details(true, window, cx);
            }))
            .on_key_down(cx.listener(Self::pressed))
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(|view, _, window, cx| view.back(&Back, window, cx)),
            )
            .on_drop(cx.listener(|view, dropped: &ExternalPaths, window, cx| {
                view.add(dropped.paths().to_vec(), false, window, cx);
            }))
            .drag_over::<ExternalPaths>(move |it, _, _, _| it.bg(theme.field))
            .child(self.content(window, cx))
            .children(self.notice(theme, cx))
            .children(self.menu_at_point(theme, window, cx))
    }
}

/// Whether the user can rename and delete it.
fn is_list(place: &str) -> bool {
    place.starts_with("list:") || place.starts_with("view:")
}

/// All books, the shelves, the pages, the saved lists and the lists that have books.
fn places(shelf: &Shelf, views: &[View], lists: BTreeMap<String, String>) -> Vec<Place> {
    let mut counts = HashMap::<&str, usize>::new();
    for book in &shelf.books {
        for field in book.lists.iter().chain([&book.shelf]) {
            *counts.entry(field).or_default() += 1;
        }
    }
    counts.insert("", shelf.books.len());

    let shelves = TEXTS.shelves();
    let shelves = shelves.map(|(field, name, _)| (field.into(), name.into()));
    let place = |(field, name): (String, String)| {
        let pages = [CATALOGUE, FOR_YOU, NOTES, STATISTICS, CARE];
        let is_shelf =
            !pages.contains(&&*field) && !PAGES.map(Kind::name).contains(&&*field);
        let count = counts.get(&*field).copied().unwrap_or(0);
        let count = is_shelf.then_some(count);
        let (field, name) = (field.into(), name.into());
        Place { field, name, count }
    };
    let pages = PAGES.map(|kind| (kind.name().into(), TEXTS.kinds(kind).into()));
    let all = [(String::new(), TEXTS.all_books.into())];
    let catalogue = [
        (CATALOGUE.into(), TEXTS.catalogue.into()),
        (FOR_YOU.into(), TEXTS.for_you.into()),
        (STATISTICS.into(), TEXTS.statistics.into()),
    ];
    let all = all.into_iter().chain(catalogue);
    let views = views.iter().map(|view| {
        let found = shelf.search(&view.query).into_iter();
        let found = found.map(|book| &shelf.books[book]);
        let found = found.filter(|it| it.is_on(&view.place) && matches(it, &view.filter));
        Place {
            field: view.item().into(),
            name: SharedString::from(&view.name),
            count: Some(found.count()),
        }
    });
    let notes = [(NOTES.into(), TEXTS.notes.into())];
    let care = (CARE.into(), TEXTS.kind(Kind::Care).into());
    let care = shelf.needs_care().then_some(care);
    let pages = pages.into_iter().chain(notes).chain(care);
    let places = all.chain(shelves).chain(pages).map(place).chain(views);
    let places = places.chain(lists.into_iter().map(place));
    let is_shown = |it: &Place| it.count != Some(0) || !it.field.starts_with("list:");
    places.filter(is_shown).collect()
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::field;
    use gpui::{TestAppContext, VisualTestContext};
    use std::time::Instant;
    use tempfile::TempDir;

    /// A window with books, of which the last is the newest.
    pub fn open<'a>(
        titles: impl IntoIterator<Item = &'a str>,
        cx: &mut TestAppContext,
    ) -> (TempDir, Entity<LibraryView>, VisualTestContext) {
        let folder = tempfile::tempdir().unwrap();
        let folders = Folders::inside(folder.path());
        let book = |(number, title): (usize, &str)| {
            let set = json!({ "title": title, "author": "Ende", "added": number });
            let set = set.as_object().unwrap().clone();
            let item = format!("book:{number}");
            Change {
                item,
                set,
                time: None,
            }
        };
        let books = titles.into_iter().enumerate().map(book).collect();
        folders.open().unwrap().change(books).unwrap();

        cx.update(bind_keys);
        cx.update(field::bind_keys);
        cx.executor().allow_parking();
        let (view, mut cx) = cx.add_window_view(|window, cx| {
            LibraryView::new(Start::new(folders), None, window, cx)
        });
        wait(&view, &mut cx, |view| {
            view.is_loaded && view.covers.is_some()
        });
        (folder, view, cx)
    }

    /// The library has a thread of its own, which the clock of the tests does not know.
    #[track_caller]
    pub fn wait(
        view: &Entity<LibraryView>,
        cx: &mut VisualTestContext,
        is_done: impl Fn(&LibraryView) -> bool,
    ) {
        let start = Instant::now();
        while !view.read_with(cx, |view, _| is_done(view)) {
            let state = view.read_with(cx, |view, _| {
                (
                    view.loading,
                    view.pictures.len(),
                    view.visible.clone(),
                    view.columns,
                )
            });
            assert!(
                start.elapsed() < Duration::from_secs(120),
                "never: {state:?}"
            );
            thread::sleep(Duration::from_millis(5));
            cx.run_until_parked_with_frame();
        }
    }

    pub fn titles(view: &LibraryView) -> Vec<&str> {
        let books = view.shown.iter().map(|&book| &view.shelf.books[book]);
        books.map(|book| book.title.as_str()).collect()
    }

    fn saved(
        view: &Entity<LibraryView>,
        cx: &mut VisualTestContext,
        item: &str,
    ) -> Value {
        let folders = view.read_with(cx, |view, _| view.folders.clone());
        folders.open().unwrap().store.item(item).unwrap().into()
    }

    #[gpui::test]
    fn finds_removes_and_restores_a_book_by_keyboard(cx: &mut TestAppContext) {
        let (_folder, view, mut cx) = open(["Momo", "Dune"], cx);
        let cx = &mut cx;
        assert_eq!(view.read_with(cx, |view, _| view.shown.len()), 2);

        cx.simulate_input("mom");
        wait(&view, cx, |view| titles(view) == ["Momo"]);
        cx.simulate_keystrokes("enter down");
        wait(&view, cx, |view| view.details.is_some());
        cx.simulate_keystrokes("delete");
        wait(&view, cx, |view| {
            view.shelf.books.len() == 1 && view.shown.is_empty()
        });
        assert!(view.read_with(cx, |view, _| view.details.is_none()));

        cx.simulate_keystrokes(secondary!("z"));
        wait(&view, cx, |view| view.shelf.books.len() == 2);
        cx.simulate_keystrokes(secondary!("f"));
        cx.simulate_keystrokes("escape");
        wait(&view, cx, |view| titles(view) == ["Dune", "Momo"]);
    }

    #[gpui::test]
    fn restores_the_only_book(cx: &mut TestAppContext) {
        let (_folder, view, mut cx) = open(["Momo"], cx);
        let cx = &mut cx;
        cx.simulate_keystrokes("down");
        wait(&view, cx, |view| view.details.is_some());
        cx.simulate_keystrokes("delete");
        wait(&view, cx, |view| view.shelf.books.is_empty());
        cx.simulate_keystrokes(secondary!("z"));
        wait(&view, cx, |view| view.shelf.books.len() == 1);
    }

    #[gpui::test]
    fn saves_what_was_typed_when_the_window_closes(cx: &mut TestAppContext) {
        let (_folder, view, mut cx) = open(["Momo", "Dune"], cx);
        let cx = &mut cx;
        cx.simulate_keystrokes("down");
        wait(&view, cx, |view| view.details.is_some());

        view.update_in(cx, |view, window, cx| {
            view.details.as_ref().unwrap().focus_notes(window, cx);
        });
        cx.simulate_input("né👨‍👩‍👧x");
        cx.simulate_keystrokes("left backspace enter up shift-end delete");
        assert!(cx.simulate_close());

        assert_eq!(saved(&view, cx, "book:1")["notes"], "\nx");
    }

    #[gpui::test]
    fn keeps_the_covers_of_three_screens(cx: &mut TestAppContext) {
        let (_folder, view, mut cx) = open(vec!["Momo"; 500], cx);
        let cx = &mut cx;
        let is_ready = |view: &LibraryView| {
            let screens = 2 * view.visible.len();
            view.loading == 0 && view.pictures.len() == screens
        };
        wait(&view, cx, |view| !view.visible.is_empty() && is_ready(view));

        // Drawing again must not load them again.
        view.update(cx, |_, cx| cx.notify());
        cx.run_until_parked_with_frame();
        assert!(view.read_with(cx, |view, _| is_ready(view)));

        view.update(cx, |view, cx| {
            view.scroll.scroll_to_item(20, ScrollStrategy::Top);
            cx.notify();
        });
        wait(&view, cx, |view| {
            view.visible.contains(&(21 * view.columns))
        });
        wait(&view, cx, |view| {
            view.loading == 0 && view.pictures.len() == 3 * view.visible.len()
        });
    }

    /// Adds a book with a file, chooses it and lets `spoil` change the file.
    fn open_story(
        spoil: impl Fn(PathBuf),
        cx: &mut TestAppContext,
    ) -> (TempDir, Entity<LibraryView>, VisualTestContext, String) {
        cx.update(crate::reader::bind_keys);
        let (folder, view, mut cx) = open([], cx);
        let file = folder.path().join("story.txt");
        fs::write(
            &file,
            "One morning he woke from troubled dreams. ".repeat(900),
        )
        .unwrap();
        let mut library = Folders::inside(folder.path()).open().unwrap();
        let added = library.add(&[file], &|_, _, _| None).unwrap().remove(0);
        let item = added.unwrap();
        spoil(library.file(&item).unwrap().unwrap());

        view.update_in(&mut cx, |view, window, cx| view.reload(window, cx));
        wait(&view, &mut cx, |view| view.shown.len() == 1);
        cx.simulate_keystrokes("down");
        wait(&view, &mut cx, |view| view.details.is_some());
        cx.simulate_keystrokes("enter");
        (folder, view, cx, item)
    }

    #[gpui::test]
    fn saves_the_position_when_the_window_closes(cx: &mut TestAppContext) {
        let (_folder, view, mut cx, item) = open_story(|_| (), cx);
        let cx = &mut cx;
        wait(&view, cx, |view| view.reader.is_some());
        cx.simulate_keystrokes("right space");
        assert!(cx.simulate_close());

        assert!(saved(&view, cx, &item)["position"]["part"].as_f64() > Some(0.0));
        let folders = view.read_with(cx, |view, _| view.folders.clone());
        let days = folders.open().unwrap().days().unwrap();
        assert!(days.values().sum::<i64>() >= 2);
    }

    #[gpui::test]
    fn stays_usable_if_a_book_cannot_be_opened(cx: &mut TestAppContext) {
        let empty = |file| fs::write(file, "").unwrap();
        let remove = |file| fs::remove_file(file).unwrap();
        for spoil in [empty as fn(PathBuf), remove] {
            let (_folder, view, mut cx, _) = open_story(spoil, cx);
            let cx = &mut cx;
            wait(&view, cx, |view| {
                matches!(view.message, Some(Message::Failed(_)))
            });
            assert!(view.read_with(cx, |view, _| view.reader.is_none()));
            cx.simulate_keystrokes(secondary!("f"));
            cx.simulate_input("nothing");
            wait(&view, cx, |view| view.shown.is_empty());
        }
    }

    #[gpui::test]
    fn opens_a_file_it_was_started_with(cx: &mut TestAppContext) {
        let (folder, _, _) = open(["Emma"], cx);
        let folders = Folders::inside(folder.path());
        fs::write(folders.settings(), r#"{"is_online": false}"#).unwrap();
        let names = ["one.txt", "two.txt"];
        let files = names.map(|name| {
            let file = folder.path().join(name);
            fs::write(&file, format!("The story of {name}")).unwrap();
            file
        });
        let mut start = |files: &[PathBuf]| {
            let mut start = Start::new(folders.clone());
            start.files = files.to_vec();
            cx.add_window_view(|window, cx| LibraryView::new(start, None, window, cx))
        };

        let (view, mut visual) = start(&files[..1]);
        wait(&view, &mut visual, |view| view.reader.is_some());
        let (view, mut visual) = start(&files);
        wait(&view, &mut visual, |view| view.shown.len() == 3);
        wait(&view, &mut visual, |view| view.message.is_none());
        assert!(view.read_with(&visual, |view, _| view.reader.is_none()));
    }
}
