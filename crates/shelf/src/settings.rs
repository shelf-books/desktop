// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

//! What the user can choose for this computer, and the page to do it.

use crate::{
    books::{Column, Layout, Picture},
    catalogue::Download,
    details::{labelled, time_text},
    keeper::Every,
    library_view::{Librarian, LibraryView, Message},
    places::Visit,
    sides::Sides,
    sources::SOURCES,
    texts::TEXTS,
    theme::{Colors, GAP, SERIF, Theme, choose_colors, icon},
};
use anyhow::{Result, ensure};
use gpui::{
    App, Bounds, Context, Div, ElementId, FocusHandle, FontWeight, PathPromptOptions,
    Pixels, Point, Role, ScrollHandle, SharedString, Size, Stateful, Task, Window,
    WindowBounds, actions, div, point, prelude::*, px, size,
};
use jiff::ZonedDateTime;
use library::{Find, Goals, Library, Sort, replace_file};
use serde::{Deserialize, Serialize};
use std::{
    cell::Cell,
    fs, iter,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

pub const SMALLEST_WINDOW: Size<Pixels> = Size {
    width: px(960.0),
    height: px(560.0),
};
/// Enough for the tab with the most, a note and all sources.
const SECTIONS: usize = 1 + SOURCES.len();
/// Its row on the page.
pub const DEVICES_ROW: usize = 4;
/// Of the page, from which two sections are side by side.
const TWO_COLUMNS: f32 = 720.0;
const LINE_WIDTH: f32 = 640.0;
const IMPORTED_AT_ONCE: usize = 20;
/// So that many changes in a row are exchanged only once.
const SYNC_DELAY: Duration = Duration::from_secs(2);
/// What the user hardly notices while the window closes.
const QUICK_SYNC: Duration = Duration::from_millis(500);

/// Returns the books and adds what could not be read to the last argument.
type Import = fn(&mut Library, &Path, Find, &mut Vec<String>) -> Result<Vec<String>>;

actions!(shelf, [OpenSettings]);

/// Stays on this device.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// None is the folder `Shelf` in the documents.
    pub books: Option<PathBuf>,
    /// None follows the system.
    pub colors: Option<Colors>,
    /// Whether to ask others for books and covers.
    pub is_online: bool,
    pub shared_folder: Option<PathBuf>,
    /// Their new books are added.
    pub watched: Vec<PathBuf>,
    /// None is a folder beside the library.
    pub backup_folder: Option<PathBuf>,
    pub backup_every: Every,
    pub sides: Sides,
    /// Of the table.
    pub columns: Vec<Column>,
    pub goals: Goals,
    pub left: Left,
}

/// How the window was when it was closed.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Left {
    /// Its place and size, None at the first start.
    window: Option<[f32; 4]>,
    is_maximized: bool,
    pub layout: Layout,
    pub sort: Sort,
    pub is_grouped: bool,
    pub visit: Visit,
}

impl Left {
    pub fn bounds(&self, cx: &App) -> WindowBounds {
        let usual = size(px(1280.0), px(820.0));
        let last = self.window.map(|[x, y, width, height]| {
            let size = size(px(width), px(height)).max(&SMALLEST_WINDOW);
            Bounds::new(point(px(x), px(y)), size)
        });
        // The screen it was on can be gone.
        let is_seen = |bounds: &Bounds<_>| {
            let displays = cx.displays().into_iter();
            displays
                .map(|it| it.bounds())
                .any(|it| it.contains(&bounds.center()))
        };
        let size = last.map_or(usual, |last| last.size);
        let last = last.filter(is_seen);
        let bounds = last.unwrap_or_else(|| Bounds::centered(None, size, cx));
        match self.is_maximized {
            true => WindowBounds::Maximized(bounds),
            false => WindowBounds::Windowed(bounds),
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            books: None,
            colors: None,
            is_online: true,
            shared_folder: None,
            watched: Vec::new(),
            backup_folder: None,
            backup_every: Every::Day,
            sides: Sides::default(),
            columns: vec![Column::Title, Column::Author, Column::Shelf, Column::Added],
            goals: Goals::new(),
            left: Left::default(),
        }
    }
}

impl Settings {
    /// A missing or broken file is like one where nothing was chosen.
    pub fn read(file: &Path) -> Settings {
        let content = fs::read(file).unwrap_or_default();
        serde_json::from_slice(&content).unwrap_or_default()
    }

    fn write(&self, file: &Path) -> Result<()> {
        replace_file(file, &serde_json::to_vec_pretty(self)?)
    }
}

pub struct SettingsPage {
    pub saved: Settings,
    pub is_open: bool,
    pub shows_sources: bool,
    pub focus: FocusHandle,
    sections: [FocusHandle; SECTIONS],
    pub scroll: ScrollHandle,
    is_books_folder_missing: bool,
    /// The same as in `saved`, for `Covers` that are in use.
    pub is_online: Arc<AtomicBool>,
    pub download: Option<Download>,
    /// Has a library and a thread of its own, because an exchange can take seconds.
    pub syncer: Option<Librarian>,
    next_sync: Task<()>,
    last_sync: Option<Sync>,
}

/// How an exchange with the shared folder ended.
enum Sync {
    Missing,
    Failed(String),
    Done {
        time: ZonedDateTime,
        took: Duration,
        unreadable: Vec<String>,
        has_changed: bool,
    },
}

impl SettingsPage {
    pub fn open(saved: Settings, cx: &mut Context<LibraryView>) -> SettingsPage {
        choose_colors(saved.colors, cx);
        SettingsPage {
            is_online: Arc::new(saved.is_online.into()),
            saved,
            download: None,
            is_open: false,
            shows_sources: false,
            focus: cx.focus_handle(),
            sections: [(); SECTIONS].map(|()| cx.focus_handle()),
            scroll: ScrollHandle::new(),
            is_books_folder_missing: false,
            syncer: None,
            next_sync: Task::ready(()),
            last_sync: None,
        }
    }
}

impl LibraryView {
    pub fn open_settings(
        &mut self,
        _: &OpenSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.reader.is_some() {
            return;
        }
        self.save_details(window, cx);
        self.settings.is_open = true;
        self.settings.shows_sources = false;
        window.focus(&self.settings.focus, cx);
        self.keep_soon(Duration::ZERO, window, cx);
        cx.notify();

        let books = self.settings.saved.books.clone();
        let is_missing = move |_: &mut _| Ok(books.is_some_and(|it| !it.is_dir()));
        self.ask(window, cx, is_missing, |view, is_missing, _, cx| {
            view.settings.is_books_folder_missing = is_missing;
            cx.notify();
        });
    }

    pub fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_settings(cx);
        window.focus(&self.books, cx);
    }

    pub fn leave_settings(&mut self, cx: &mut Context<Self>) {
        self.settings.is_open = false;
        self.cancel_pairing(cx);
        cx.notify();
    }

    pub fn change_settings(
        &mut self,
        change: impl FnOnce(&mut Settings),
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        change(&mut self.settings.saved);
        cx.notify();

        let (settings, file) = (self.settings.saved.clone(), self.folders.settings());
        let saved = self.librarian.run(move |_| settings.write(&file));
        self.after(saved, window, cx, |view, (), window, cx| {
            then(view, window, cx);
        });
    }

    pub fn remember_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let bounds = window.window_bounds();
        let (place, size) = (bounds.get_bounds().origin, bounds.get_bounds().size);
        let window_was = [place.x, place.y, size.width, size.height].map(f32::from);
        // The catalogue would be asked before the user wants something.
        let visit = Some(&self.visit).filter(|visit| !visit.is_catalogue());
        let mut visit = visit.cloned().unwrap_or_default();
        // Anything else that was typed would look like missing books.
        let query = self.open_view().map(|view| view.query.clone());
        visit.query = query.unwrap_or_default().into();
        let left = Left {
            window: Some(window_was),
            is_maximized: matches!(bounds, WindowBounds::Maximized(_)),
            layout: self.layout,
            sort: self.sort,
            is_grouped: self.is_grouped,
            visit,
        };
        self.change_settings(|it| it.left = left, window, cx, |_, _, _| ());
    }

    fn move_books(
        &mut self,
        folder: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let change = |settings: &mut Settings| settings.books = Some(folder);
        self.change_settings(change, window, cx, |view, window, cx| {
            view.settings.is_books_folder_missing = false;
            view.librarian = view.new_librarian();
            view.forget_missing_covers();
            view.open_covers(window, cx);
            view.reload(window, cx);
        });
    }

    fn set_colors(
        &mut self,
        colors: Option<Colors>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        choose_colors(colors, cx);
        let change = |settings: &mut Settings| settings.colors = colors;
        self.change_settings(change, window, cx, |_, _, _| ());
    }

    pub fn switch_online(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let is_online = !self.settings.saved.is_online;
        self.settings.is_online.store(is_online, Relaxed);
        if is_online {
            self.forget_missing_covers();
            self.load_large_cover(window, cx);
        }
        let change = |settings: &mut Settings| settings.is_online = is_online;
        self.change_settings(change, window, cx, |_, _, _| ());
    }

    /// So they are looked for again.
    pub fn forget_missing_covers(&mut self) {
        let is_found = |picture: &mut Picture| !matches!(picture, Picture::Missing);
        self.pictures.retain(|_, picture| is_found(picture));
    }

    fn import(
        &mut self,
        path: PathBuf,
        import: Import,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.work(
            TEXTS.importing,
            window,
            cx,
            move |library, covers, report| {
                let done = Cell::new(0_usize);
                let find = |isbn: &str, title: &str, author: &str| {
                    done.set(done.get() + 1);
                    if done.get().is_multiple_of(IMPORTED_AT_ONCE) {
                        report(done.get().to_string());
                    }
                    covers.catalogue.find(isbn, title, author)
                };
                let mut failed = Vec::new();
                let books = import(library, &path, &find, &mut failed)?.len();
                if !failed.is_empty() {
                    let failed = failed.join(", ");
                    let message = format!("{}: {failed}", TEXTS.not_added);
                    return Ok(Some(Message::Failed(message.into())));
                }
                let message = format!("{}: {books}", TEXTS.imported);
                Ok(Some(Message::Done(message.into())))
            },
        );
    }

    pub fn export(
        &mut self,
        name: &str,
        export: impl FnOnce(&Library) -> Result<String> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let folder = dirs::document_dir().or_else(dirs::home_dir);
        let path = cx.prompt_for_new_path(&folder.unwrap_or_default(), Some(name));
        let path = async { path.await.unwrap_or(Ok(None)) };
        self.after(path, window, cx, move |view, path, window, cx| {
            let Some(path) = path else {
                return;
            };
            view.work(TEXTS.exporting, window, cx, move |library, _, _| {
                fs::write(&path, export(library)?)?;
                let message = format!("{}: {}", TEXTS.exported, path.display());
                Ok(Some(Message::Done(message.into())))
            });
        });
    }

    pub fn ask_for_path(
        &self,
        is_folder: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, PathBuf, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: !is_folder,
            directories: is_folder,
            multiple: false,
            prompt: None,
        });
        let paths = async { paths.await.unwrap_or(Ok(None)) };
        self.after(paths, window, cx, |view, paths, window, cx| {
            if let Some(path) = paths.into_iter().flatten().next() {
                then(view, path, window, cx);
            }
        });
    }

    fn share(
        &mut self,
        folder: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        (self.settings.last_sync, self.settings.next_sync) = (None, Task::ready(()));
        let change = |settings: &mut Settings| settings.shared_folder = folder;
        self.change_settings(change, window, cx, Self::sync);
    }

    /// Exchanges the library with the shared folder a moment later.
    pub fn sync_soon(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings.saved.shared_folder.is_none() {
            return;
        }
        self.settings.next_sync = cx.spawn_in(window, async move |view, cx| {
            cx.background_executor().timer(SYNC_DELAY).await;
            view.update_in(cx, Self::sync).ok();
        });
    }

    pub fn sync_at_closing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let last = self.settings.last_sync.as_ref();
        let is_quick = last.is_some_and(
            |it| matches!(it, Sync::Done { took, .. } if *took < QUICK_SYNC),
        );
        if !is_quick {
            return;
        }
        self.sync(window, cx);
        if let Some(syncer) = &self.settings.syncer {
            syncer.finish(4 * QUICK_SYNC);
        }
    }

    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(folder) = self.settings.saved.shared_folder.clone() else {
            return;
        };
        let syncer = self.settings.syncer.take();
        let syncer = syncer.unwrap_or_else(|| self.new_librarian());
        let shared = folder.clone();
        let synced = syncer.run(move |library| {
            let synced = library.and_then(|library| sync(library, &shared));
            Ok(synced.unwrap_or_else(|error| Sync::Failed(format!("{error:#}"))))
        });
        self.settings.syncer = Some(syncer);

        self.after(synced, window, cx, move |view, synced, window, cx| {
            if matches!(
                synced,
                Sync::Done {
                    has_changed: true,
                    ..
                }
            ) {
                view.reload(window, cx);
            }
            if view.settings.saved.shared_folder == Some(folder) {
                view.settings.last_sync = Some(synced);
                cx.notify();
            }
        });
    }

    pub fn settings_page(
        &mut self,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let shows_sources = self.settings.shows_sources;
        let (sections, rows): (_, &[usize]) = match shows_sources {
            true => (sources(theme), &[]),
            false => (self.general_sections(theme, cx), &[2, 2, 2, 2, 1, 1]),
        };
        let handles = &self.settings.sections;
        let focused = handles
            .iter()
            .position(|it| it.contains_focused(window, cx));
        if let Some(section) = focused.filter(|_| window.last_input_was_keyboard()) {
            // The last two and the sources have a row of their own.
            let row = match shows_sources {
                true => section,
                false => (section / 2).max(section.saturating_sub(4)),
            };
            self.settings.scroll.scroll_to_item(row);
        }
        let sections = sections.into_iter().zip(handles);
        let mut sections = sections.map(|(section, handle)| section.track_focus(handle));

        let (left, _) = self.side_widths(window);
        let width = f32::from(window.viewport_size().width) - left;
        let is_wide = width >= TWO_COLUMNS;
        let rows = rows.iter().map(|&count| {
            let row = div().flex().when(!is_wide, |row| row.flex_col());
            row.gap_4().pb_4().children(sections.by_ref().take(count))
        });
        let rows = rows.collect::<Vec<_>>();

        let title = div()
            .font_family(SERIF)
            .text_size(px(28.0))
            .line_height(px(36.0));
        let head = div().px(px(GAP)).py_5().flex().items_center().gap_1();
        let head = head.child(self.left_button(theme, cx));
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .track_focus(&self.settings.focus)
            .child(
                head.child(title.child(TEXTS.settings))
                    .child(self.tabs(theme, cx)),
            )
            .child(
                div()
                    .id("settings page")
                    .role(Role::Main)
                    .aria_label(TEXTS.settings)
                    .track_scroll(&self.settings.scroll)
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(GAP))
                    .children(rows)
                    .children(sections),
            )
    }

    fn tabs(&self, theme: Theme, cx: &Context<Self>) -> Stateful<Div> {
        let tabs = [(TEXTS.general, false), (TEXTS.catalogue_sources, true)];
        let tabs = tabs.map(|(label, shows_sources)| {
            theme
                .button(label, label, self.settings.shows_sources == shows_sources)
                .role(Role::Tab)
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.settings.shows_sources = shows_sources;
                    view.settings.scroll.set_offset(Point::default());
                    cx.notify();
                }))
                .child(label)
        });
        let list = div().id("tabs").role(Role::TabList).ml_4().flex().gap_1();
        list.children(tabs)
    }

    fn general_sections(&self, theme: Theme, cx: &Context<Self>) -> Vec<Stateful<Div>> {
        vec![
            self.books_section(theme, cx),
            self.watched_section(theme, cx),
            self.colors_section(theme, cx),
            self.online_section(theme, cx),
            self.catalogue_section(theme, cx),
            self.files_section(theme, cx),
            self.shared_section(theme, cx),
            self.backup_section(theme, cx),
            self.devices_section(theme, cx),
            credits_section(theme),
        ]
    }

    fn books_section(&self, theme: Theme, cx: &Context<Self>) -> Stateful<Div> {
        let settings = &self.settings;
        let folder = settings.saved.books.as_ref().unwrap_or(&self.folders.books);
        let change = text_button(theme, "books folder", TEXTS.change_folder);
        let change = change.on_click(cx.listener(|view, _, window, cx| {
            view.ask_for_path(true, window, cx, Self::move_books);
        }));
        let text = match settings.is_books_folder_missing {
            true => format!("{} {}", TEXTS.folder_missing, self.folders.books.display()),
            false => TEXTS.books_note.into(),
        };
        section(theme, icon!("library"), TEXTS.books)
            .child(row(folder.display().to_string()).child(change))
            .child(note(theme, text))
    }

    fn colors_section(&self, theme: Theme, cx: &Context<Self>) -> Stateful<Div> {
        let choices = [
            (None, TEXTS.like_system),
            (Some(Colors::Light), TEXTS.light),
            (Some(Colors::Dark), TEXTS.dark),
        ];
        let choices = choices.map(|(colors, label)| {
            theme
                .button(label, label, self.settings.saved.colors == colors)
                .role(Role::RadioButton)
                .h_auto()
                .p_2()
                .flex_col()
                .child(sample(theme, colors))
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.set_colors(colors, window, cx);
                }))
                .child(label)
        });
        let choices = div()
            .flex()
            .flex_wrap()
            .gap_1()
            .ml(px(-10.0))
            .children(choices);
        let choices = choices.id("colors").role(Role::RadioGroup);
        section(theme, icon!("palette"), TEXTS.appearance)
            .child(choices.aria_label(TEXTS.appearance))
    }

    fn online_section(&self, theme: Theme, cx: &Context<Self>) -> Stateful<Div> {
        let is_online = self.settings.saved.is_online;
        let track = div()
            .w(px(36.0))
            .h(px(20.0))
            .p(px(2.0))
            .rounded_full()
            .flex();
        let track = match is_online {
            true => track.bg(theme.accent).justify_end(),
            false => track.bg(theme.muted),
        };
        let knob = div().size(px(16.0)).rounded_full().bg(theme.page);
        let switch = theme
            .button("online", TEXTS.look_up, false)
            .role(Role::Switch)
            .aria_toggled(is_online.into())
            .mx(px(-10.0))
            .on_click(cx.listener(|view, _, window, cx| view.switch_online(window, cx)))
            .child(div().flex_1().child(TEXTS.look_up))
            .child(track.child(knob));
        section(theme, icon!("globe"), TEXTS.online)
            .child(switch)
            .child(note(theme, TEXTS.online_note))
    }

    fn files_section(&self, theme: Theme, cx: &Context<Self>) -> Stateful<Div> {
        let imports: [(_, _, Import); 2] = [
            (TEXTS.calibre, true, import_calibre),
            (TEXTS.reading_lists, false, import_csv),
        ];
        let imports = imports.map(|(label, is_folder, import)| {
            let button = text_button(theme, label, label);
            button.on_click(cx.listener(move |view, _, window, cx| {
                view.ask_for_path(
                    is_folder,
                    window,
                    cx,
                    move |view, path, window, cx| {
                        view.import(path, import, window, cx);
                    },
                );
            }))
        });
        type Export = fn(&Library) -> Result<String>;
        let exports: [(_, _, Export); 2] = [
            ("CSV", "Shelf.csv", Library::export_csv),
            ("JSON", "Shelf.json", Library::export_json),
        ];
        let exports = exports.map(|(label, name, export)| {
            let button = text_button(theme, label, label);
            button.on_click(cx.listener(move |view, _, window, cx| {
                view.export(name, export, window, cx);
            }))
        });
        section(theme, icon!("arrow-left-right"), TEXTS.import_export)
            .child(labelled(
                theme,
                TEXTS.import,
                div().flex().children(imports),
            ))
            .child(labelled(
                theme,
                TEXTS.export,
                div().flex().children(exports),
            ))
    }

    fn shared_section(&self, theme: Theme, cx: &Context<Self>) -> Stateful<Div> {
        let folder = self.settings.saved.shared_folder.as_ref();
        let label = match folder {
            Some(_) => TEXTS.change_folder,
            None => TEXTS.choose_folder,
        };
        let choose = text_button(theme, "shared folder", label);
        let choose = choose.on_click(cx.listener(|view, _, window, cx| {
            view.ask_for_path(true, window, cx, |view, folder, window, cx| {
                view.share(Some(folder), window, cx);
            });
        }));
        let row = match folder {
            Some(folder) => {
                let stop = text_button(theme, "stop sharing", TEXTS.stop);
                let stop = stop.on_click(cx.listener(|view, _, window, cx| {
                    view.share(None, window, cx);
                }));
                row(folder.display().to_string()).child(choose).child(stop)
            }
            None => div().flex().ml(px(-10.0)).child(choose),
        };
        let state = self.settings.last_sync.as_ref().map(Sync::text);
        section(theme, icon!("folder-sync"), TEXTS.shared_folder)
            .child(row)
            .children(state.map(|state| note(theme, state)))
            .child(note(theme, TEXTS.shared_note))
    }
}

impl Sync {
    fn text(&self) -> String {
        match self {
            Sync::Missing => TEXTS.shared_missing.into(),
            Sync::Failed(error) => format!("{}: {error}", TEXTS.failed),
            Sync::Done { unreadable, .. } if !unreadable.is_empty() => {
                format!("{}: {}", TEXTS.not_added, unreadable.join(", "))
            }
            Sync::Done { time, .. } => {
                let time = time_text(time.timestamp().as_millisecond());
                format!("{}: {time}", TEXTS.last_synced)
            }
        }
    }
}

fn sync(library: &mut Library, folder: &Path) -> Result<Sync> {
    if !folder.is_dir() {
        return Ok(Sync::Missing);
    }
    let start = Instant::now();
    let before = library.store.have()?;
    let unreadable = library.sync_folder(folder)?;
    Ok(Sync::Done {
        time: ZonedDateTime::now(),
        took: start.elapsed(),
        unreadable,
        has_changed: library.store.have()? != before,
    })
}

fn import_calibre(
    library: &mut Library,
    folder: &Path,
    find: Find,
    failed: &mut Vec<String>,
) -> Result<Vec<String>> {
    ensure!(folder.join("metadata.db").is_file(), TEXTS.not_calibre);
    library.import_calibre(folder, true, find, failed)
}

fn import_csv(
    library: &mut Library,
    path: &Path,
    find: Find,
    _: &mut Vec<String>,
) -> Result<Vec<String>> {
    library.import_csv(path, find)
}

fn credits_section(theme: Theme) -> Stateful<Div> {
    let source = link(theme, env!("CARGO_PKG_REPOSITORY"));
    let fonts = "Figtree, Fraunces, Literata, Atkinson Hyperlegible (OFL 1.1)";
    let iroh = "iroh, n0 (MIT, Apache-2.0)";
    let text = |text| div().px(px(10.0)).child(note(theme, text));
    let version = concat!(env!("CARGO_PKG_VERSION"), " (MIT)");
    section(theme, icon!("info"), TEXTS.credits)
        .child(labelled(theme, "Shelf", text(version)))
        .child(labelled(theme, TEXTS.source, div().flex().child(source)))
        .child(labelled(theme, TEXTS.fonts, text(fonts)))
        .child(labelled(theme, TEXTS.icons, text("Lucide (ISC)")))
        .child(labelled(theme, TEXTS.connection, text(iroh)))
}

fn sources(theme: Theme) -> Vec<Stateful<Div>> {
    let about = note(theme, TEXTS.catalogue_sources_note).px_2().pb_2();
    let sources = SOURCES.iter().map(move |&(name, licence, address)| {
        let column = || div().flex_1().min_w_0();
        let link = theme
            .button("link", format!("{name}, {licence}"), false)
            .role(Role::Link)
            .h_auto()
            .py_1()
            .on_click(move |_, _, cx| cx.open_url(address))
            .child(column().text_color(theme.accent).child(name))
            .child(column().text_color(theme.muted).child(licence));
        div().id(address).child(link)
    });
    iter::once(about).chain(sources).collect()
}

/// The window in small in these colours. Without a choice it is half light, half dark.
fn sample(theme: Theme, colors: Option<Colors>) -> Div {
    let parts = match colors {
        Some(colors) => vec![colors],
        None => vec![Colors::Light, Colors::Dark],
    };
    let parts = parts.into_iter().map(|colors| {
        let colors = colors.theme();
        let line = |color| div().h(px(4.0)).rounded_full().bg(color);
        let side = div().w(px(12.0)).h_full().flex_none().bg(colors.side);
        let lines = div().flex_1().p_2().flex().flex_col().gap_1();
        let lines = lines.child(line(colors.accent)).child(line(colors.muted));
        div()
            .flex_1()
            .flex()
            .bg(colors.page)
            .child(side)
            .child(lines)
    });
    div()
        .w(px(104.0))
        .h(px(60.0))
        .flex()
        .overflow_hidden()
        .rounded_md()
        .border_1()
        .border_color(theme.hairline())
        .children(parts)
}

pub fn section(theme: Theme, picture: &[u8], title: &'static str) -> Stateful<Div> {
    let heading = div()
        .id("heading")
        .role(Role::Heading)
        .aria_label(title)
        .pb_2()
        .flex()
        .items_center()
        .gap_2()
        .font_family(SERIF)
        .text_xl()
        .line_height(px(28.0))
        .child(icon(picture, theme.muted));
    div()
        .id(title)
        .role(Role::Region)
        .aria_label(title)
        .flex_1()
        .min_w_0()
        .p_5()
        .rounded_xl()
        .bg(theme.side)
        .flex()
        .flex_col()
        .child(heading.child(title))
}

/// Text at the left. Buttons that are added are at the right.
pub fn row(text: String) -> Div {
    let text = div().flex_1().min_w_0().child(text);
    div()
        .min_h(px(36.0))
        .py_1()
        .mr(px(-10.0))
        .flex()
        .items_center()
        .child(text)
}

pub fn note(theme: Theme, text: impl Into<SharedString>) -> Stateful<Div> {
    let text = text.into();
    div()
        .id(text.clone())
        .role(Role::Paragraph)
        .aria_label(text.clone())
        .max_w(px(LINE_WIDTH))
        .text_color(theme.muted)
        .child(text)
}

pub fn link(theme: Theme, address: &'static str) -> Stateful<Div> {
    text_button(theme, address, address.trim_start_matches("https://"))
        .role(Role::Link)
        .on_click(move |_, _, cx| cx.open_url(address))
}

pub fn text_button(
    theme: Theme,
    id: impl Into<ElementId>,
    label: &'static str,
) -> Stateful<Div> {
    let button = theme.button(id, label, false).text_color(theme.accent);
    button.font_weight(FontWeight::SEMIBOLD).child(label)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        folders::Folders,
        library_view::{
            Start,
            tests::{open, wait},
        },
    };
    use futures::executor::block_on;
    use gpui::{Entity, TestAppContext, VisualTestContext, WindowAppearance};
    use library::Order;

    fn choose(path: &Path, cx: &VisualTestContext) {
        let path = path.to_owned();
        cx.platform()
            .simulate_path_prompt_response(|_| Some(vec![path]));
    }

    fn saved(folder: &Path) -> Settings {
        Settings::read(&Folders::inside(folder).settings())
    }

    fn items(folder: &Path) -> Vec<String> {
        let library = Folders::inside(folder).open().unwrap();
        let books = library.shelf(Order::Added).unwrap().books;
        books.into_iter().map(|book| book.item).collect()
    }

    fn import(
        content: &str,
        folder: &Path,
        view: &Entity<LibraryView>,
        cx: &mut VisualTestContext,
    ) {
        let path = folder.join("books.csv");
        fs::write(&path, content).unwrap();
        view.update_in(cx, |view, window, cx| {
            view.import(path, import_csv, window, cx);
        });
        wait(view, cx, |view| {
            matches!(view.message, Some(Message::Done(_)))
        });
    }

    #[gpui::test]
    fn opens_changes_and_leaves_by_keyboard(cx: &mut TestAppContext) {
        let (folder, view, mut cx) = open(["Momo"], cx);
        let cx = &mut cx;
        cx.simulate_keystrokes(secondary!(","));
        assert!(view.read_with(cx, |view, _| view.settings.is_open));

        // The side bar, two tabs, two folders, three choices of colours, then the switch.
        cx.simulate_keystrokes("tab tab tab tab tab tab tab tab tab space");
        wait(&view, cx, |_| !saved(folder.path()).is_online);
        cx.simulate_keystrokes("shift-tab enter");
        wait(&view, cx, |_| {
            saved(folder.path()).colors == Some(Colors::Dark)
        });

        cx.simulate_keystrokes("escape down");
        wait(&view, cx, |view| view.details.is_some());
        assert!(view.read_with(cx, |view, _| !view.settings.is_open));

        cx.simulate_keystrokes(secondary!(","));
        cx.simulate_keystrokes(secondary!("f"));
        cx.simulate_input("nothing");
        wait(&view, cx, |view| view.shown.is_empty());
        assert!(view.read_with(cx, |view, _| !view.settings.is_open));
    }

    #[gpui::test]
    fn shows_the_sources_in_a_tab_of_their_own(cx: &mut TestAppContext) {
        let (_folder, view, mut cx) = open(["Momo"], cx);
        let cx = &mut cx;
        let shows_sources = |view: &LibraryView, _: &App| view.settings.shows_sources;
        cx.simulate_keystrokes(secondary!(","));
        assert!(!view.read_with(cx, shows_sources));

        cx.simulate_keystrokes("tab tab tab enter tab tab enter");
        assert!(view.read_with(cx, shows_sources));
        assert_eq!(cx.platform().opened_url().as_deref(), Some(SOURCES[1].2));

        cx.simulate_keystrokes("escape");
        cx.simulate_keystrokes(secondary!(","));
        assert!(!view.read_with(cx, shows_sources));
    }

    #[gpui::test]
    fn keeps_the_settings_after_a_restart(cx: &mut TestAppContext) {
        let (folder, view, mut visual) = open(["Momo"], cx);
        let books = folder.path().join("other");
        fs::create_dir(&books).unwrap();
        view.update_in(&mut visual, |view, window, cx| {
            view.set_colors(Some(Colors::Dark), window, cx);
            view.move_books(books.clone(), window, cx);
        });
        wait(&view, &mut visual, |_| saved(folder.path()).books.is_some());

        let folders = Folders::inside(folder.path());
        let start = |cx: &mut TestAppContext| {
            let folders = folders.clone();
            let (_, mut cx) = cx.add_window_view(|window, cx| {
                LibraryView::new(Start::new(folders), None, window, cx)
            });
            cx.update(|window, cx| {
                assert_eq!(window.appearance(), WindowAppearance::Light);
                Theme::of(window, cx)
            })
        };
        assert!(start(cx) == Colors::Dark.theme());
        assert_eq!(folders.books_folder(), books);

        fs::remove_dir(books).unwrap();
        assert_eq!(folders.books_folder(), folders.books);
        fs::write(folders.settings(), "{").unwrap();
        assert!(start(cx) == Colors::Light.theme());
    }

    #[gpui::test]
    fn opens_the_window_as_it_was_left(cx: &mut TestAppContext) {
        let (folder, view, mut visual) = open(["Emma", "Momo"], cx);
        let visual = &mut visual;
        let search = view.read_with(visual, |view, _| view.search.clone());
        search.update(visual, |search, cx| search.update("mo", cx));
        let saved = |view: &LibraryView| view.open_view().is_some();
        view.update_in(visual, |view, window, cx| {
            view.show_as(Layout::Table, cx);
            view.is_grouped = true;
            view.sort_by(Order::Title, window, cx);
            view.ask_for_name("With mo", window, cx);
            view.name_given(window, cx);
        });
        wait(&view, visual, saved);
        search.update(visual, |search, cx| search.update("", cx));
        view.update_in(visual, |view, window, cx| {
            view.remember_window(window, cx);
        });
        let folders = Folders::inside(folder.path());
        let is_written = |_: &LibraryView| {
            Settings::read(&folders.settings())
                .left
                .visit
                .view
                .is_some()
        };
        wait(&view, visual, is_written);

        let (again, mut visual) = cx.add_window_view(|window, cx| {
            LibraryView::new(Start::new(folders.clone()), None, window, cx)
        });
        wait(&again, &mut visual, |view| view.shown.len() == 1);
        again.read_with(&visual, |view, _| {
            assert!(saved(view) && view.is_grouped && view.layout == Layout::Table);
            assert_eq!(view.sort.order, Order::Title);
            assert_eq!(view.place_name(), "With mo");
        });
    }

    #[gpui::test]
    fn finds_old_and_new_files_in_another_folder(cx: &mut TestAppContext) {
        let (folder, view, mut cx) = open([], cx);
        let cx = &mut cx;
        let add = |name: &str| {
            let file = folder.path().join(name);
            fs::write(&file, name.repeat(9)).unwrap();
            let mut library = Folders::inside(folder.path()).open().unwrap();
            let book = library.add(&[file], &|_, _, _| None).unwrap().remove(0);
            let path = library.file(book.as_ref().unwrap()).unwrap().unwrap();
            (book.unwrap(), path)
        };
        let (old, old_path) = add("old.txt");
        let (moved, moved_path) = add("moved.txt");

        cx.simulate_keystrokes(secondary!(","));
        cx.simulate_keystrokes("tab tab tab tab enter");
        let books = folder.path().join("other");
        fs::create_dir(&books).unwrap();
        // The settings are on disk before the library knows the folder.
        view.update(cx, |view, _| view.settings.is_books_folder_missing = true);
        choose(&books, cx);
        wait(&view, cx, |view| !view.settings.is_books_folder_missing);
        fs::rename(moved_path, books.join("renamed.txt")).unwrap();

        let find = |book: String, cx: &VisualTestContext| {
            let work = move |library: &mut Library| library.file(&book);
            block_on(view.read_with(cx, |view, _| view.librarian.ask(work))).unwrap()
        };
        assert_eq!(find(old, cx), Some(old_path));
        let books = books.canonicalize().unwrap();
        assert_eq!(find(moved, cx), Some(books.join("renamed.txt")));
        assert!(add("new.txt").1.starts_with(books));
    }

    #[gpui::test]
    fn asks_nobody_when_switched_off(cx: &mut TestAppContext) {
        for (is_online, prefix) in [(true, "work:5"), (false, "book:")] {
            let (folder, view, mut cx) = open([], cx);
            let cx = &mut cx;
            // Kept answers, so that this test needs no internet. Named by their question.
            let answers = folder.path().join("cache").join("answers");
            fs::create_dir_all(&answers).unwrap();
            let answer = r#"{"results": [{"id": 5, "language": "de", "title": "Momo",
                "authors": [{"id": 9, "name": "Ende"}], "year": 1973}]}"#;
            fs::write(answers.join(MOMO), answer).unwrap();
            if !is_online {
                view.update_in(cx, LibraryView::switch_online);
            }

            import("Title,Author\nMomo,Ende", folder.path(), &view, cx);

            assert!(items(folder.path())[0].starts_with(prefix));
        }
    }

    const MOMO: &str =
        "cef339a1456eb2699541dcf93eddfa917c25302bfda290a175a9abb793805322.json";

    #[gpui::test]
    fn imports_as_one_step_and_exports(cx: &mut TestAppContext) {
        let (folder, view, mut cx) = open(["Dune"], cx);
        let cx = &mut cx;
        view.update_in(cx, LibraryView::switch_online);
        import(
            "Title,Author\nMomo,Ende\nEmma,Austen",
            folder.path(),
            &view,
            cx,
        );
        wait(&view, cx, |view| view.shown.len() == 3);

        let export = folder.path().join("export.csv");
        view.update_in(cx, |view, window, cx| {
            view.export("Shelf.csv", Library::export_csv, window, cx);
        });
        cx.platform()
            .simulate_new_path_selection(|_| Some(export.clone()));
        wait(&view, cx, |_| export.exists());
        assert!(fs::read_to_string(export).unwrap().contains("Emma,Austen"));

        cx.simulate_keystrokes(secondary!("z"));
        wait(&view, cx, |view| view.shown.len() == 1);
    }

    #[gpui::test]
    fn exchanges_books_with_the_shared_folder(cx: &mut TestAppContext) {
        let (_folder, view, mut cx) = open(["Momo"], cx);
        let cx = &mut cx;
        let shared = tempfile::tempdir().unwrap();
        let phone = r#"{"entries": [{"work": -7, "updated": 9, "title": "Emma"}]}"#;
        fs::write(shared.path().join("shelf-sync-phone.json"), phone).unwrap();
        let own = || {
            let files = fs::read_dir(shared.path()).unwrap().flatten();
            let files = files.map(|file| fs::read_to_string(file.path()).unwrap());
            files.filter(|text| text != phone).collect::<String>()
        };

        cx.advance_clock(SYNC_DELAY);
        assert!(
            own().is_empty(),
            "it is off until the user chooses a folder"
        );
        view.update_in(cx, |view, window, cx| {
            view.share(Some(shared.path().into()), window, cx);
        });
        wait(&view, cx, |view| view.shown.len() == 2);
        assert!(own().contains("Momo"));

        // A change is written some time later.
        cx.simulate_keystrokes("down delete");
        wait(&view, cx, |view| view.shown.len() == 1);
        let before = own();
        cx.advance_clock(SYNC_DELAY);
        wait(&view, cx, |_| own() != before);

        let before = own();
        view.update(cx, |view, _| {
            view.settings.last_sync = Some(Sync::Done {
                time: ZonedDateTime::now(),
                took: Duration::ZERO,
                unreadable: Vec::new(),
                has_changed: false,
            });
        });
        cx.simulate_keystrokes(secondary!("z"));
        assert!(cx.simulate_close());
        assert!(own() != before, "it did not wait for the last change");

        fs::write(shared.path().join("shelf-sync-phone.json"), "{").unwrap();
        view.update_in(cx, LibraryView::sync);
        wait(&view, cx, |view| {
            let last = view.settings.last_sync.as_ref();
            last.is_some_and(|it| it.text().ends_with("shelf-sync-phone.json"))
        });

        fs::remove_dir_all(shared.path()).unwrap();
        view.update_in(cx, LibraryView::sync);
        wait(&view, cx, |view| {
            matches!(view.settings.last_sync, Some(Sync::Missing))
        });
        let has_failed =
            |view: &LibraryView| matches!(view.message, Some(Message::Failed(_)));
        assert!(!view.read_with(cx, |view, _| has_failed(view)));
    }
}
