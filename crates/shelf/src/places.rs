// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

//! Where the middle of the window can go: shelves, lists, and a page for every author,
//! series, category, tag and language, in the library or in the whole catalogue.

use crate::{
    books::Layout,
    care::{CARE, LENT, REMOVED, TWICE},
    catalogue::CATALOGUE,
    covers::Covers,
    library_view::{LibraryView, Message},
    recommendations::FOR_YOU,
    settings::text_button,
    statistics::STATISTICS,
    texts::TEXTS,
    theme::{GAP, SERIF, Theme, icon},
};
use gpui::{
    AnyElement, Context, Div, KeyDownEvent, Role, ScrollStrategy, SharedString, Stateful,
    Window, actions, div, prelude::*, px, relative, uniform_list,
};
use jiff::{Timestamp, civil::Date};
use library::{
    Change, Entry, Found, Kind, LENGTHS, Shelf, View, Wanted, author_of, matches,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    ops::Range,
    sync::Arc,
};

actions!(shelf, [Back]);

pub const BACK_KEY: &str = match cfg!(target_os = "macos") {
    true => "cmd-[",
    false => "alt-left",
};

/// The kinds that have pages of their own, and an entry in the sidebar.
pub const PAGES: [Kind; 5] = [
    Kind::Author,
    Kind::Series,
    Kind::Category,
    Kind::Tag,
    Kind::Language,
];
const ENTRY_WIDTH: f32 = 240.0;
const ENTRY_GAP: f32 = 16.0;
const SHORT_BIOGRAPHY: usize = 3;

/// What the middle shows.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Visit {
    /// See `Book::is_on`. The name of a kind alone is the list of all its values.
    pub place: SharedString,
    /// Whether it shows the books of the whole catalogue.
    pub is_whole: bool,
    /// The number of the author or series in the catalogue, if it is known.
    pub id: Option<u32>,
    /// See `library::matches`.
    pub filter: BTreeSet<String>,
    pub query: SharedString,
    /// The item of the saved list that was opened, see `library::View`.
    pub view: Option<SharedString>,
}

/// What was found for a visit.
#[derive(Default)]
pub struct Shown {
    pub shelf: Arc<Shelf>,
    pub shown: Vec<usize>,
    pub values: Vec<Entry>,
    /// Why a book is suggested, by its item.
    pub reasons: HashMap<String, SharedString>,
    pub error: Option<anyhow::Error>,
}

impl Visit {
    pub fn to(place: impl Into<SharedString>) -> Visit {
        Visit {
            place: place.into(),
            ..Visit::default()
        }
    }

    pub fn is_catalogue(&self) -> bool {
        self.is_whole || self.place == CATALOGUE || self.is_for_you()
    }

    pub fn is_for_you(&self) -> bool {
        self.place == FOR_YOU
    }

    /// Whether it shows books because they need care.
    pub fn is_care(&self) -> bool {
        matches!(self.page(), Some((Kind::Care, _)))
    }

    pub fn is_removed(&self) -> bool {
        self.place == REMOVED
    }

    /// Whether the order the user chose does not count here.
    pub fn has_own_order(&self) -> bool {
        let is_series = matches!(self.page(), Some((Kind::Series, _)));
        is_series || [TWICE, LENT].contains(&&*self.place)
    }

    /// The kind of which all values are shown.
    pub fn index(&self) -> Option<Kind> {
        if self.place == CARE {
            return Some(Kind::Care);
        }
        PAGES.into_iter().find(|kind| kind.name() == &*self.place)
    }

    /// The author, series and so on whose page this is.
    pub fn page(&self) -> Option<(Kind, &str)> {
        Kind::of(&self.place)
    }

    pub fn wanted(&self, query: &str, sort: &'static str) -> Wanted {
        let page = self.page().map(|_| self.place.to_string());
        Wanted {
            query: query.into(),
            places: self.filter.iter().cloned().chain(page).collect(),
            id: self.id,
            sort,
        }
    }

    /// Looks for it in the library.
    pub fn find(&self, shelf: Arc<Shelf>, query: &str) -> Shown {
        let mut shown = shelf.search(match self.index() {
            Some(_) => "",
            None => query,
        });
        if let Some(kind) = self.index() {
            let values = match kind {
                Kind::Care => shelf.care(),
                _ => shelf.values(kind, &shown),
            };
            let names = shelf.named(query, usize::MAX);
            let is_found = |it: &Entry| {
                let label = label(kind, &it.label).to_lowercase();
                names
                    .iter()
                    .any(|name| (name.kind, &name.value) == (kind, &it.value))
                    || label.contains(&query.trim().to_lowercase())
            };
            let is_all = query.trim().is_empty();
            let values = values.into_iter().filter(|it| is_all || is_found(it));
            let values = values.collect();
            return Shown {
                shelf,
                values,
                ..Shown::default()
            };
        }

        shown.retain(|&book| {
            let book = &shelf.books[book];
            (self.is_removed() || book.is_on(&self.place)) && matches(book, &self.filter)
        });
        match self.page() {
            Some((Kind::Series, _)) => {
                shown.sort_by_key(|&book| shelf.books[book].volume);
            }
            _ if self.place == TWICE => {
                shown.sort_by_key(|&book| shelf.books[book].twin);
            }
            // Those that are away for the longest time first.
            _ if self.place == LENT => {
                shown.sort_by_key(|&book| shelf.books[book].lent_on);
            }
            _ => {}
        }
        Shown {
            shelf,
            shown,
            ..Shown::default()
        }
    }

    /// Looks for it in the catalogue, or says why it cannot.
    pub fn browse(
        &self,
        covers: &Covers,
        own: &Shelf,
        query: &str,
        sort: &'static str,
    ) -> Shown {
        let catalogue = &covers.catalogue;
        if let Some(kind) = self.index() {
            return match catalogue.values(kind, query, TEXTS.language) {
                Ok(values) => Shown {
                    values,
                    ..Shown::default()
                },
                Err(error) => error.into(),
            };
        }
        match catalogue.browse(&self.wanted(query, sort), TEXTS.language) {
            Ok(books) => {
                let shelf = Shelf::of_catalogue(books, own);
                // The catalogue has searched for itself, but not among these.
                let shown = match self.page() {
                    Some((Kind::Author | Kind::Series, _)) => shelf.search(query),
                    _ => (0..shelf.books.len()).collect(),
                };
                Shown {
                    shelf: shelf.into(),
                    shown,
                    ..Shown::default()
                }
            }
            Err(error) => error.into(),
        }
    }
}

impl From<anyhow::Error> for Shown {
    fn from(error: anyhow::Error) -> Shown {
        Shown {
            error: Some(error),
            ..Shown::default()
        }
    }
}

/// How the window calls a value whose `label` the library knows.
pub fn label(kind: Kind, label: &str) -> SharedString {
    match kind {
        Kind::Language => TEXTS.language_name(label),
        Kind::Shelf if label.is_empty() => TEXTS.no_shelf.into(),
        Kind::Shelf => {
            let shelves = TEXTS.shelves();
            let shelf = shelves.iter().find(|(shelf, ..)| *shelf == label);
            shelf.map_or(label, |(_, name, _)| name).to_owned().into()
        }
        Kind::Decade => format!("{label}–{}", label.parse().unwrap_or(0) + 9).into(),
        Kind::Length => {
            let start = label.parse().unwrap_or(0);
            let next = LENGTHS.into_iter().find(|it| *it > start);
            let range = match next {
                Some(next) if start == LENGTHS[0] => format!("< {next}"),
                Some(next) => format!("{start}–{}", next - 1),
                None => format!("≥ {start}"),
            };
            format!("{range} {}", TEXTS.of_pages).into()
        }
        Kind::Finished => period_name(label).into(),
        Kind::Reading => format!("{}: {}", TEXTS.read, period_name(label)).into(),
        Kind::Care => TEXTS.care(label),
        Kind::Rating => "★"
            .repeat(label.parse::<usize>().unwrap_or(0).min(5))
            .into(),
        _ => label.to_owned().into(),
    }
}

/// Such as `December 2026` for `2026-12`.
fn period_name(value: &str) -> String {
    if let Ok(day) = value.parse::<Date>() {
        return day.strftime(TEXTS.date_format).to_string();
    }
    let month = value.split_once('-').and_then(|(year, month)| {
        let month = month.parse::<usize>().ok()?.checked_sub(1)?;
        Some(format!("{} {year}", TEXTS.months.get(month)?))
    });
    month.unwrap_or_else(|| value.into())
}

impl LibraryView {
    /// Opens another place. `Back` returns to this one.
    pub fn go(&mut self, visit: Visit, cx: &mut Context<Self>) {
        self.leave_settings(cx);
        self.is_book_open = false;
        self.close_comparison(cx);
        if visit != self.visit {
            let mut earlier = std::mem::replace(&mut self.visit, visit);
            earlier.query = self.search.read(cx).text().to_owned().into();
            self.earlier.push(earlier);
        }
        self.show_visit(cx);
    }

    fn show_visit(&mut self, cx: &mut Context<Self>) {
        let query = self.visit.query.clone();
        self.search
            .update(cx, |search, cx| search.update(&query, cx));
        self.menu.close();
        self.suggestions.close();
        self.is_biography_open = false;
        self.scroll_to_top();
        self.place = None;
        if self.several.is_some() {
            self.forget_selected();
            self.chosen = None;
        }
        self.show_books(cx);
        self.load_page(cx);
        cx.notify();
    }

    pub fn open_place(&mut self, place: SharedString, cx: &mut Context<Self>) {
        if place == STATISTICS {
            return self.open_statistics(cx);
        }
        let view = self.views.iter().find(|view| view.item() == place.as_ref());
        if let Some(view) = view.cloned() {
            let visit = Visit {
                filter: view.filter,
                query: view.query.into(),
                view: Some(place),
                ..Visit::to(view.place)
            };
            return self.go(visit, cx);
        }
        // What was typed is also looked for on another shelf, but it is no author.
        let is_index = Visit::to(place.clone()).index().is_some();
        let text = self.search.read(cx).text().to_owned();
        let is_kept = !is_index && self.visit.view.is_none();
        let query = if is_kept { text } else { String::new() };
        let visit = Visit {
            query: query.into(),
            ..Visit::to(place)
        };
        self.go(visit, cx);
    }

    /// The page of an author, a series and so on. Without own books it shows those of the
    /// catalogue.
    pub fn open_page(
        &mut self,
        kind: Kind,
        value: &str,
        id: Option<u32>,
        cx: &mut Context<Self>,
    ) {
        let place = kind.place(value);
        let is_whole = !self.newest.books.iter().any(|book| book.is_on(&place));
        let visit = Visit {
            is_whole,
            id,
            ..Visit::to(place)
        };
        self.go(visit, cx);
    }

    pub fn back(&mut self, _: &Back, _: &mut Window, cx: &mut Context<Self>) {
        if self.reader.is_some() {
            return;
        }
        if self.close_comparison(cx) {
            return;
        }
        if self.is_book_open {
            self.is_book_open = false;
            return cx.notify();
        }
        if let Some(earlier) = self.earlier.pop() {
            self.leave_settings(cx);
            self.visit = earlier;
            self.show_visit(cx);
        }
    }

    fn show_whole(&mut self, is_whole: bool, cx: &mut Context<Self>) {
        self.visit.is_whole = is_whole;
        self.visit.filter.clear();
        self.menu.close();
        self.scroll_to_top();
        self.show_books(cx);
        cx.notify();
    }

    /// Asks the catalogue about the author or the series of this page.
    pub fn load_page(&mut self, cx: &mut Context<Self>) {
        self.page = Value::Null;
        let (Some(covers), Some((kind, name))) = (self.covers.clone(), self.visit.page())
        else {
            return;
        };
        if ![Kind::Author, Kind::Series].contains(&kind) {
            return;
        }
        let (name, known, visit) = (name.to_owned(), self.visit.id, self.visit.clone());
        cx.spawn(async move |view, cx| {
            let load = async move {
                let catalogue = &covers.catalogue;
                let id = catalogue.number(kind, &name, known)?;
                let page = match kind {
                    Kind::Author => catalogue.author(id, TEXTS.language)?,
                    _ => catalogue.series(id, TEXTS.language)?,
                };
                Ok::<_, anyhow::Error>((id, page))
            };
            // Without an answer the page only has books.
            let Ok((id, page)) = cx.background_spawn(load).await else {
                return;
            };
            view.update(cx, |view, cx| {
                if view.visit.place == visit.place {
                    view.visit.id = Some(id);
                    view.page = page;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    pub fn remember_names(&mut self, values: &[Entry]) {
        let is_tag = |it: &&Entry| [Kind::Category, Kind::Tag].contains(&it.kind);
        let names = values.iter().filter(is_tag);
        self.names
            .extend(names.map(|it| (it.place(), it.label.clone())));
    }

    pub fn name_of(&self, kind: Kind, value: &str) -> SharedString {
        match self.names.get(&kind.place(value)) {
            Some(name) if !self.newest.tags.contains_key(value) => name.clone().into(),
            _ => label(kind, &self.newest.label(kind, value)),
        }
    }

    /// The saved list that is shown.
    pub fn open_view(&self) -> Option<&View> {
        let item = self.visit.view.as_ref()?;
        self.views.iter().find(|view| view.item() == item.as_ref())
    }

    pub fn place_name(&self) -> SharedString {
        if let Some(view) = self.open_view() {
            return SharedString::from(&view.name);
        }
        if let Some((kind, value)) = self.visit.page() {
            return self.name_of(kind, value);
        }
        let open = self.places.iter().find(|it| it.field == self.visit.place);
        open.map_or(TEXTS.all_books.into(), |place| place.name.clone())
    }

    /// Below the heading of a page: what is known about it, and whose books to show.
    pub fn page_head(&self, theme: Theme, cx: &Context<Self>) -> Option<Div> {
        let is_care = self.visit.is_care() || self.visit.place == CARE;
        let has_head = self.visit.page().is_some() || self.visit.index().is_some();
        if is_care || !has_head {
            return None;
        }
        let whole = [
            (false, "own books", TEXTS.own_books),
            (true, "whole catalogue", TEXTS.whole_catalogue),
        ];
        let whole = whole.map(|(is_whole, id, name)| {
            theme
                .button(id, name, self.visit.is_whole == is_whole)
                .role(Role::RadioButton)
                .h(px(28.0))
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.show_whole(is_whole, cx);
                }))
                .child(name)
        });
        let whole = div().flex().gap_1().ml(px(-10.0)).children(whole);
        let facts = self.page_facts().map(|facts| {
            let line = div().id("facts").role(Role::Paragraph);
            line.aria_label(facts.clone())
                .text_color(theme.muted)
                .child(facts)
        });
        let head = div().px(px(GAP)).pb_4().flex().flex_col().gap_2();
        Some(
            head.children(facts)
                .children(self.biography(theme, cx))
                .child(whole.children(self.missing_button(theme, cx))),
        )
    }

    /// The volumes of this series that are not in the library.
    fn missing(&self) -> Vec<Found> {
        if !matches!(self.visit.page(), Some((Kind::Series, _))) {
            return Vec::new();
        }
        let volumes = Vec::<Found>::deserialize(&self.page["works"]);
        let mut volumes = volumes.unwrap_or_default();
        let own = self.newest.books.iter().map(|book| book.item.as_str());
        let own: HashSet<_> = own.collect();
        volumes.retain(|it| !own.contains(format!("work:{}", it.id).as_str()));
        volumes
    }

    fn missing_button(&self, theme: Theme, cx: &Context<Self>) -> Option<Stateful<Div>> {
        let count = self.missing().len();
        let add = |view: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            let volumes = view.missing().into_iter().map(|volume| {
                let set = json!({
                    "title": volume.title, "author": author_of(&volume),
                    "language": volume.language, "shelf": "Want", "removed": null,
                    "added": Timestamp::now().as_millisecond(),
                });
                Change {
                    item: format!("work:{}", volume.id),
                    set: set.as_object().cloned().unwrap_or_default(),
                    time: None,
                }
            });
            let volumes: Vec<_> = volumes.collect();
            let text = format!("{} {}", volumes.len(), TEXTS.volumes_added);
            view.edit(window, cx, |library| library.change(volumes));
            view.show_for_a_moment(Message::Undoable(text.into()), cx);
        };
        let button = text_button(theme, "missing volumes", TEXTS.add_volumes);
        let button = button.h(px(28.0));
        let button = button.on_click(cx.listener(move |view, _, window, cx| {
            add(view, window, cx);
        }));
        (count > 0).then_some(button)
    }

    fn page_facts(&self) -> Option<SharedString> {
        let (kind, _) = self.visit.page()?;
        let place = &self.visit.place;
        let own = self.newest.books.iter().filter(|book| book.is_on(place));
        if kind == Kind::Series {
            let volumes = self.page["works"].as_array()?.len();
            let own: Vec<_> = own.collect();
            let read = own.iter().filter(|book| book.shelf == "Read").count();
            let read_text = format!("{read} {}", TEXTS.read.to_lowercase());
            let own = own.len();
            return Some(
                format!("{own} / {volumes} {} · {read_text}", TEXTS.volumes).into(),
            );
        }
        let year = |name: &str| self.page[name].as_i64().map(|year| year.to_string());
        let years = match (year("born"), year("died")) {
            (None, None) => None,
            (born, died) => {
                let [born, died] = [born, died].map(Option::unwrap_or_default);
                Some(format!("{born}–{died}"))
            }
        };
        let texts = |name: &str| {
            let texts = self.page[name].as_array().into_iter().flatten();
            texts.filter_map(|it| Some(it.as_str()?.to_owned())).take(3)
        };
        let facts: Vec<_> = years
            .into_iter()
            .chain(texts("nationality"))
            .chain(texts("occupations"))
            .collect();
        (!facts.is_empty()).then(|| facts.join(" · ").into())
    }

    fn biography(&self, theme: Theme, cx: &Context<Self>) -> Option<Stateful<Div>> {
        let text = self.page["bio"]
            .as_str()
            .or(self.page["bio"]["text"].as_str())?;
        let text = SharedString::from(text.replace('*', ""));
        let is_open = self.is_biography_open;
        Some(
            theme
                .button("biography", text.clone(), false)
                .aria_expanded(is_open)
                .h_auto()
                .mx(px(-10.0))
                .max_w(px(720.0))
                .on_click(cx.listener(|view, _, _, cx| {
                    view.is_biography_open ^= true;
                    cx.notify();
                }))
                .child(
                    div()
                        .min_w_0()
                        .when(!is_open, |it| {
                            it.line_clamp(SHORT_BIOGRAPHY).text_ellipsis()
                        })
                        .child(text),
                ),
        )
    }

    /// All authors, series and so on, side by side.
    pub fn index(&mut self, window: &Window, cx: &mut Context<Self>) -> Div {
        let theme = Theme::of(window, cx);
        if self.values.is_empty() {
            let is_named = matches!(
                self.visit.index(),
                Some(Kind::Author | Kind::Series) if self.visit.is_whole
            );
            let hint = match is_named && self.search.read(cx).text().is_empty() {
                true => TEXTS.type_name,
                false => TEXTS.nothing_known,
            };
            let hint = div().px(px(GAP)).text_color(theme.muted).child(hint);
            return div().track_focus(&self.books).flex_1().child(hint);
        }

        let width = self.middle_width(window) - 2.0 * GAP;
        self.columns = (width / ENTRY_WIDTH).floor().max(1.0) as usize;
        let rows = uniform_list(
            "values",
            self.values.len().div_ceil(self.columns),
            cx.processor(|view, rows, window, cx| view.index_rows(rows, window, cx)),
        );
        let list = div()
            .id("index")
            .role(Role::ListBox)
            .aria_label(self.place_name())
            .track_focus(&self.books)
            .size_full()
            .child(rows.track_scroll(&self.scroll).size_full());
        div().flex_1().min_h_0().child(list)
    }

    fn index_rows(
        &mut self,
        rows: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = Theme::of(window, cx);
        self.visible = rows.start * self.columns..rows.end * self.columns;
        let columns = self.columns as f32;
        let width = self.middle_width(window) - 2.0 * GAP + ENTRY_GAP;
        let width = width / columns - ENTRY_GAP;
        let row = |row: usize| {
            let end = ((row + 1) * self.columns).min(self.values.len());
            let entries = (row * self.columns..end).map(|place| {
                let entry = &self.values[place];
                self.index_entry(place, entry, width, theme, cx)
            });
            let row = div().px(px(GAP)).flex().gap(px(ENTRY_GAP));
            row.children(entries).into_any_element()
        };
        rows.map(row).collect()
    }

    fn index_entry(
        &self,
        place: usize,
        entry: &Entry,
        width: f32,
        theme: Theme,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let name = label(entry.kind, &entry.label);
        let count = (entry.count > 0).then(|| TEXTS.number(entry.count));
        let is_chosen = self.place == Some(place);
        let has_progress = entry.kind == Kind::Series && !self.visit.is_whole;
        let progress = has_progress.then(|| progress(entry, theme));
        div()
            .id(place)
            .role(Role::ListBoxOption)
            .aria_label(format!("{name}, {}", entry.count))
            .aria_position_in_set(place + 1)
            .aria_size_of_set(self.values.len())
            .aria_selected(is_chosen)
            .when(is_chosen, |it| it.aria_active_descendant().bg(theme.field))
            .hover(move |it| it.bg(theme.field))
            .w(px(width))
            .flex_none()
            .h(px(44.0))
            .px_2()
            .flex()
            .items_center()
            .gap_3()
            .border_b_1()
            .border_color(theme.hairline())
            .cursor_pointer()
            .on_click(cx.listener(move |view, _, _, cx| view.open_entry(place, cx)))
            .child(div().flex_1().font_family(SERIF).truncate().child(name))
            .children(progress)
            .child(div().text_xs().text_color(theme.muted).children(count))
    }

    fn open_entry(&mut self, place: usize, cx: &mut Context<Self>) {
        let Some(entry) = self.values.get(place) else {
            return;
        };
        let visit = Visit {
            is_whole: self.visit.is_whole,
            id: entry.id,
            ..Visit::to(entry.place())
        };
        self.go(visit, cx);
    }

    /// The keys that choose something in the list of all values.
    pub fn index_pressed(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        if key == "enter" {
            return self.open_entry(self.place.unwrap_or(0), cx);
        }
        let Some(step) = self.step(key, self.columns) else {
            return;
        };
        let last = self.values.len().saturating_sub(1);
        let next = self
            .place
            .map_or(0, |place| place.saturating_add_signed(step));
        self.place = Some(next.min(last));
        let row = next.min(last) / self.columns;
        self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        cx.stop_propagation();
        cx.notify();
    }

    /// How far a key moves in rows of `columns`.
    pub fn step(&self, key: &str, columns: usize) -> Option<isize> {
        let columns = columns as isize;
        Some(match key {
            "left" => -1,
            "right" => 1,
            "up" => -columns,
            "down" => columns,
            "pageup" => -(self.visible.len() as isize),
            "pagedown" => self.visible.len() as isize,
            "home" => isize::MIN,
            "end" => isize::MAX,
            _ => return None,
        })
    }

    pub fn back_button(&self, theme: Theme, cx: &Context<Self>) -> Option<Stateful<Div>> {
        let has_page = self.is_book_open || self.compared.is_some();
        if self.earlier.is_empty() && !has_page {
            return None;
        }
        let button = theme.icon_button("back", TEXTS.back, icon!("arrow-left"), false);
        let button = button.aria_keyshortcuts("Alt+ArrowLeft").mr_1();
        Some(button.on_click(cx.listener(|view, _, window, cx| {
            view.back(&Back, window, cx);
        })))
    }

    /// A name that opens its page.
    pub fn page_link(
        theme: Theme,
        kind: Kind,
        value: &str,
        name: &str,
        id: Option<u32>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let text = name.to_owned();
        let name = label(kind, name);
        let value = value.to_owned();
        theme
            .button(SharedString::from(kind.place(&value)), name.clone(), false)
            .role(Role::Link)
            .h(px(28.0))
            .max_w_full()
            .on_click(cx.listener(move |view, _, _, cx| {
                view.names.insert(kind.place(&value), text.clone());
                view.open_page(kind, &value, id, cx);
            }))
            .child(div().min_w_0().truncate().child(name))
    }

    /// The buttons at the right that choose how books are shown.
    pub fn layout_buttons(&self, theme: Theme, cx: &Context<Self>) -> [Stateful<Div>; 2] {
        let layouts = [
            (Layout::Covers, TEXTS.covers, icon!("layout-grid")),
            (Layout::Table, TEXTS.table, icon!("rows-3")),
        ];
        layouts.map(|(layout, label, picture)| {
            theme
                .icon_button(label, label, picture, self.layout == layout)
                .on_click(cx.listener(move |view, _, _, cx| view.show_as(layout, cx)))
        })
    }
}

/// How many of the books of a series were read.
fn progress(entry: &Entry, theme: Theme) -> Stateful<Div> {
    let label = format!(
        "{} / {} {}",
        entry.read,
        entry.count,
        TEXTS.read.to_lowercase()
    );
    let share = entry.read as f32 / entry.count.max(1) as f32;
    bar(share, theme)
        .w(px(40.0))
        .flex_none()
        .id("progress")
        .role(Role::ProgressIndicator)
        .aria_label(label)
}

pub fn bar(share: f32, theme: Theme) -> Div {
    let done = div().h_full().rounded_full().bg(theme.accent);
    div()
        .h(px(4.0))
        .rounded_full()
        .overflow_hidden()
        .bg(theme.field)
        .child(done.w(relative(share.min(1.0))))
}

/// The picture of a kind in the sidebar and in suggestions.
pub fn picture(kind: Kind) -> &'static [u8] {
    match kind {
        Kind::Author => icon!("user"),
        Kind::Series => icon!("library"),
        Kind::Category => icon!("shapes"),
        Kind::Language => icon!("languages"),
        Kind::Rating => icon!("star"),
        Kind::Shelf => icon!("bookmark"),
        Kind::Length => icon!("book-open"),
        Kind::Finished | Kind::Reading => icon!("circle-check"),
        Kind::Care => icon!("eye"),
        Kind::Tag | Kind::Decade => icon!("tag"),
    }
}

pub fn small_icon(picture: &[u8], theme: Theme) -> gpui::Svg {
    icon(picture, theme.muted).size(px(16.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        catalogue::tests::put_catalogue,
        library_view::tests::{open, titles, wait},
    };
    use gpui::{Entity, TestAppContext, VisualTestContext};
    use library::Change;
    use serde_json::json;
    use tempfile::TempDir;

    /// A library with two books of the catalogue and the catalogue itself.
    fn open_known(
        cx: &mut TestAppContext,
    ) -> (TempDir, Entity<LibraryView>, VisualTestContext) {
        let (folder, view, mut cx) = open(["Momo"], cx);
        put_catalogue(folder.path(), &view, &mut cx);
        let ids = view.read_with(&cx, |view, _| {
            let catalogue = &view.covers.as_ref().unwrap().catalogue;
            ["chamber of secrets", "dune"].map(|query| {
                let found = catalogue.search(query).unwrap();
                (found[0].id, found[0].title.clone())
            })
        });
        let books = ids.map(|(id, title)| {
            let set = json!({ "title": title, "author": "Somebody", "added": 9 });
            Change {
                item: format!("work:{id}"),
                set: set.as_object().unwrap().clone(),
                time: None,
            }
        });
        let changes = books.into();
        view.update_in(&mut cx, |view, window, cx| {
            let change = |library: &mut library::Library| library.change(changes);
            view.ask(window, cx, change, |view, _, window, cx| {
                view.reload(window, cx);
            });
        });
        wait(&view, &mut cx, |view| {
            let known = view.newest.books.iter().filter(|it| !it.tags.is_empty());
            known.count() == 2 && view.learning.is_none()
        });
        (folder, view, cx)
    }

    #[gpui::test]
    fn opens_a_series_and_finds_the_way_back(cx: &mut TestAppContext) {
        let (_folder, view, mut cx) = open_known(cx);
        let cx = &mut cx;

        view.update(cx, |view, cx| view.open_place("series".into(), cx));
        wait(&view, cx, |view| view.values.len() == 1);
        view.update_in(cx, |view, window, cx| window.focus(&view.books, cx));
        cx.simulate_keystrokes("down enter");
        wait(&view, cx, |view| {
            view.shown.len() == 1 && view.page["works"].is_array()
        });
        view.update(cx, |view, cx| view.show_whole(true, cx));
        wait(&view, cx, |view| view.shown.len() > 2);
        let owned = view.read_with(cx, |view, _| {
            let books = view.shelf.books.iter();
            books.map(|book| book.added > 0).collect::<Vec<_>>()
        });
        assert_eq!(owned[..3], [false, true, false], "the volumes are in order");

        cx.simulate_keystrokes(BACK_KEY);
        wait(&view, cx, |view| view.visit.place == "series");
        cx.simulate_keystrokes(BACK_KEY);
        wait(&view, cx, |view| view.shown.len() == 3);
        assert!(view.read_with(cx, |view, _| view.earlier.is_empty()));
    }

    #[gpui::test]
    fn filters_the_library_and_the_catalogue(cx: &mut TestAppContext) {
        let (_folder, view, mut cx) = open_known(cx);
        let cx = &mut cx;
        let filter = |places: &[&str], cx: &mut VisualTestContext| {
            let places = places.iter().map(|it| (*it).into()).collect();
            view.update(cx, |view, cx| {
                view.visit.filter = places;
                view.show_books(cx);
            });
        };

        filter(&["author:Ende", "author:Somebody"], cx);
        wait(&view, cx, |view| view.shown.len() == 3);
        filter(&["author:Somebody", "decade:1960"], cx);
        wait(&view, cx, |view| titles(view) == ["Dune"]);

        view.update(cx, |view, cx| view.open_place(CATALOGUE.into(), cx));
        wait(&view, cx, |view| view.shown.len() > 3);
        filter(&["decade:1960", "language:en"], cx);
        wait(&view, cx, |view| titles(view) == ["Dune"]);
        cx.simulate_keystrokes(BACK_KEY);
        wait(&view, cx, |view| {
            view.shown.len() == 1 && !view.visit.is_catalogue()
        });
        assert_eq!(view.read_with(cx, |view, _| view.visit.filter.len()), 2);
    }

    #[gpui::test]
    fn suggestions_lead_to_authors_and_new_books(cx: &mut TestAppContext) {
        let (_folder, view, mut cx) = open_known(cx);
        let cx = &mut cx;

        cx.simulate_input("some");
        wait(&view, cx, |view| view.suggestions.is_open());
        cx.simulate_keystrokes("down enter");
        wait(&view, cx, |view| {
            view.visit.place == "author:Somebody" && view.shown.len() == 2
        });

        cx.simulate_keystrokes(secondary!("f"));
        cx.simulate_input("foundation");
        wait(&view, cx, |view| view.suggestions.count() == 2);
        cx.simulate_keystrokes("down enter");
        wait(&view, cx, |view| {
            let details = view.details.as_ref();
            details.is_some_and(|it| it.is_new && it.work["title"] == "Foundation")
        });
    }

    #[gpui::test]
    fn adds_and_removes_tags(cx: &mut TestAppContext) {
        let (_folder, view, mut cx) = open_known(cx);
        let cx = &mut cx;
        view.update(cx, |view, cx| {
            view.open_page(Kind::Decade, "1960", None, cx)
        });
        wait(&view, cx, |view| view.shown.len() == 1);
        view.update_in(cx, |view, window, cx| view.choose(0, window, cx));
        wait(&view, cx, |view| view.details.is_some());
        let tags = |view: &LibraryView| {
            let tags = view.facts().tags.into_iter();
            tags.map(|tag| tag.slug).collect::<Vec<_>>()
        };
        let before = view.read_with(cx, |view, _| tags(view));
        assert!(before.len() > 1);

        let (field, name) = library::tag("Beach  reads");
        let set = json!({ field: name, format!("tag:{}", before[0]): "" });
        view.update_in(cx, |view, window, cx| view.change(set, window, cx));

        let mut after = before[1..].to_vec();
        after.push("beach-reads".into());
        wait(&view, cx, |view| tags(view) == after);
        view.update(cx, |view, cx| {
            view.open_page(Kind::Tag, "beach-reads", None, cx);
            assert_eq!(view.place_name(), "Beach reads");
        });
        wait(&view, cx, |view| view.shown.len() == 1);
    }
}
