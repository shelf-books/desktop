// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

//! The books in the middle of the window, as covers or as a table.

use crate::{
    care::{LENT, lent_text},
    catalogue::CATALOGUE,
    covers::RATIO,
    details::date_text,
    groups::Line,
    library_view::{Add, LibraryView},
    places::label,
    texts::TEXTS,
    theme::{GAP, SERIF, Theme, icon, shadow},
};
use gpui::{
    AnyElement, ClickEvent, Context, Div, ListOffset, MouseButton, MouseDownEvent,
    ObjectFit, RenderImage, Rgba, Role, SharedString, Window, canvas, div, img,
    linear_color_stop, linear_gradient, list, prelude::*, px, relative, rgb,
    uniform_list,
};
use library::{Book, Kind, Order, Tag};
use serde::{Deserialize, Serialize};
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    ops::Range,
    sync::Arc,
};

/// Covers are about this wide, so that they fill the window evenly.
const COVER_WIDTH: f32 = 150.0;
/// Enough for almost all windows, so covers stay sharp.
const LOADED_COVER_WIDTH: f32 = 168.0;
const CAPTION_HEIGHT: f32 = 72.0;
/// With the reason why a book is suggested.
const REASON_HEIGHT: f32 = 124.0;
const SMALL_COVER_WIDTH: f32 = 18.0;
const ROW_HEIGHT: f32 = 36.0;

/// For books without a cover. The text on them is `ON_CLOTH`.
const CLOTH: [u32; 6] = [0x5d3b3a, 0x39504a, 0x3d4a63, 0x6a5232, 0x574560, 0x4c5638];
const ON_CLOTH: u32 = 0xf3e9d8;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub enum Layout {
    #[default]
    Covers,
    Table,
}

impl Layout {
    /// How wide covers are read from the disk.
    pub fn cover_width(self) -> f32 {
        match self {
            Layout::Covers => LOADED_COVER_WIDTH,
            Layout::Table => SMALL_COVER_WIDTH,
        }
    }
}

/// What the table can show.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum Column {
    Title,
    Author,
    Series,
    Shelf,
    Rating,
    Language,
    Categories,
    Tags,
    Description,
    Year,
    Pages,
    Lists,
    Added,
    Finished,
    Lent,
}

impl Column {
    pub const ALL: [Column; 15] = [
        Column::Title,
        Column::Author,
        Column::Series,
        Column::Shelf,
        Column::Rating,
        Column::Language,
        Column::Categories,
        Column::Tags,
        Column::Description,
        Column::Year,
        Column::Pages,
        Column::Lists,
        Column::Added,
        Column::Finished,
        Column::Lent,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Column::Title => TEXTS.title,
            Column::Author => TEXTS.author,
            Column::Series => TEXTS.series,
            Column::Shelf => TEXTS.shelf,
            Column::Rating => TEXTS.rating,
            Column::Language => TEXTS.language_heading,
            Column::Categories => TEXTS.categories,
            Column::Tags => TEXTS.tags,
            Column::Description => TEXTS.description,
            Column::Year => TEXTS.year,
            Column::Pages => TEXTS.pages,
            Column::Lists => TEXTS.lists,
            Column::Added => TEXTS.added,
            Column::Finished => TEXTS.finished,
            Column::Lent => TEXTS.lent_to,
        }
    }

    /// How the books can be sorted by it.
    pub fn order(self) -> Option<Order> {
        Some(match self {
            Column::Title => Order::Title,
            Column::Author => Order::Author,
            Column::Series => Order::Series,
            Column::Shelf => Order::Shelf,
            Column::Rating => Order::Rating,
            Column::Language => Order::Language,
            Column::Year => Order::Year,
            Column::Pages => Order::Pages,
            Column::Added => Order::Added,
            Column::Finished => Order::Finished,
            Column::Categories
            | Column::Tags
            | Column::Description
            | Column::Lists
            | Column::Lent => {
                return None;
            }
        })
    }

    /// For short values, which would otherwise be cut off beside many columns.
    fn fixed_width(self) -> Option<f32> {
        match self {
            Column::Year | Column::Pages => Some(68.0),
            Column::Rating | Column::Language => Some(100.0),
            Column::Added | Column::Finished | Column::Shelf => Some(116.0),
            _ => None,
        }
    }

    /// The part of the other columns in the rest of the width.
    fn part(self) -> f32 {
        match self {
            _ if self.fixed_width().is_some() => 0.0,
            Column::Title => 4.0,
            Column::Description => 5.0,
            _ => 2.5,
        }
    }
}

pub enum Picture {
    Loading,
    Missing,
    Ready(Arc<RenderImage>),
}

impl LibraryView {
    pub fn all_books(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let theme = Theme::of(window, cx);
        if self.shown.is_empty() {
            return self.no_books(theme, cx);
        }

        let is_table = self.layout == Layout::Table;
        let list = match self.layout {
            Layout::Table => {
                let rows = cx.processor(|view, rows, window, cx| {
                    view.table_rows(rows, window, cx)
                });
                let rows = uniform_list("rows", self.line_count(), rows);
                rows.track_scroll(&self.scroll)
                    .size_full()
                    .into_any_element()
            }
            Layout::Covers => {
                self.arrange(window);
                self.cover_list(cx)
            }
        };
        let view = cx.entity();
        // After the list, which also asks for its first row alone to measure it.
        let load_covers = canvas(
            move |_, window, cx| view.update(cx, |view, cx| view.load_covers(window, cx)),
            |_, (), _, _| {},
        );
        let role = if is_table { Role::Table } else { Role::ListBox };
        let list = div()
            .id("books")
            .key_context("Books")
            .role(role)
            .aria_label(TEXTS.books)
            .aria_row_count(self.shown.len())
            .track_focus(&self.books)
            .flex_1()
            .min_h_0()
            .child(list);
        let is_scrolled = match self.has_uneven_lines() {
            true => self.uneven.logical_scroll_top() != ListOffset::default(),
            false => self.scroll.0.borrow().base_handle.offset().y < px(0.0),
        };
        // Books leave softly under the head instead of being cut off.
        let fade = linear_gradient(
            180.0,
            linear_color_stop(theme.page, 0.0),
            linear_color_stop(theme.page.alpha(0.0), 1.0),
        );
        let fade = div().absolute().top_0().w_full().h_2().bg(fade);
        div()
            .flex_1()
            .min_h_0()
            .relative()
            .flex()
            .flex_col()
            .when(is_table, |it| it.child(self.table_head(theme, window, cx)))
            .child(list)
            .when(!is_table && is_scrolled, |it| it.child(fade))
            .child(load_covers)
    }

    fn no_books(&self, theme: Theme, cx: &Context<Self>) -> Div {
        // With the focus, or else no shortcut would work.
        let middle = div().track_focus(&self.books).flex_1();
        let middle = middle.px(px(GAP)).text_color(theme.muted);
        if !self.visit.filter.is_empty() {
            let clear = theme
                .button("clear all", TEXTS.clear_filter, false)
                .text_color(theme.accent)
                .on_click(cx.listener(|view, _, _, cx| view.clear_filter(cx)))
                .child(TEXTS.clear_filter);
            let clear = div().flex().ml(px(-10.0)).pt_2().child(clear);
            return middle.child(TEXTS.nothing).child(clear);
        }
        if self.visit.is_for_you() && self.search.read(cx).text().is_empty() {
            return middle.child(TEXTS.no_suggestions);
        }
        if self.visit.is_catalogue() || self.visit.is_care() {
            return middle.child(TEXTS.nothing);
        }

        let search = theme
            .button("search catalogue", TEXTS.search_catalogue, false)
            .text_color(theme.accent)
            .on_click(cx.listener(|view, _, _, cx| {
                view.open_place(CATALOGUE.into(), cx);
            }))
            .child(TEXTS.search_catalogue);
        if !self.shelf.books.is_empty() {
            let search = div().flex().ml(px(-10.0)).pt_2().child(search);
            return middle.child(TEXTS.nothing).child(search);
        }

        let add = theme.main_button("add books", TEXTS.add_books);
        let add = add.on_click(cx.listener(|view, _, window, cx| {
            view.ask_for_files(&Add, window, cx);
        }));
        let middle = middle.flex().flex_col().items_center().justify_center();
        middle.gap_2().child(add).child(search)
    }

    /// Chooses how many covers are side by side and how wide they are.
    fn arrange(&mut self, window: &Window) {
        let width = self.middle_width(window) - GAP;
        let columns = (width / (COVER_WIDTH + GAP)).round().max(1.0);
        self.cover_width = width / columns - GAP;
        if columns as usize != self.columns {
            self.columns = columns as usize;
            self.renew_lines();
            self.keep_chosen_visible();
        }
    }

    fn cover_list(&mut self, cx: &mut Context<Self>) -> AnyElement {
        // Room for the ring around a chosen cover.
        let room = |list: Div| list.size_full().into_any_element();
        if !self.has_uneven_lines() {
            let rows =
                cx.processor(|view, rows, window, cx| view.cover_rows(rows, window, cx));
            let rows = uniform_list("covers", self.line_count(), rows).pt_2();
            let rows = rows.track_scroll(&self.scroll).size_full();
            return rows.into_any_element();
        }
        if self.uneven.item_count() != self.line_count() {
            self.renew_lines();
        }
        self.visible = 0..0;
        let line = cx.processor(|view, line: usize, window, cx| {
            let before = view.visible.clone();
            let row = view.cover_rows(line..line + 1, window, cx).pop();
            if !before.is_empty() {
                let start = before.start.min(view.visible.start);
                view.visible = start..before.end.max(view.visible.end);
            }
            row.unwrap_or_else(div).into_any_element()
        });
        room(
            div()
                .pt_2()
                .child(list(self.uneven.clone(), line).size_full()),
        )
    }

    /// Remembers which books these lines show.
    fn see(&mut self, lines: &[Line]) {
        let books = lines.iter().filter_map(|line| match line {
            Line::Books(places) => Some(places.clone()),
            Line::Heading(_) => None,
        });
        let seen = books.reduce(|first, last| first.start..last.end);
        self.visible = seen.unwrap_or(self.visible.clone());
    }

    fn cover_rows(
        &mut self,
        rows: Range<usize>,
        window: &Window,
        cx: &Context<Self>,
    ) -> Vec<Div> {
        let lines = self.lines(rows);
        self.see(&lines);
        let theme = Theme::of(window, cx);
        let row = |line: Line| match line {
            Line::Heading(group) => div().child(self.heading(group, theme).pb_3()),
            Line::Books(places) => {
                let cards = places.map(|place| self.cover_card(place, theme, window, cx));
                div().flex().gap(px(GAP)).px(px(GAP)).children(cards)
            }
        };
        lines.into_iter().map(row).collect()
    }

    fn cover_card(
        &self,
        place: usize,
        theme: Theme,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let book = &self.shelf.books[self.shown[place]];
        let picture = self.pictures.get(&(self.layout, book.item.clone()));
        let picture = picture.unwrap_or(&Picture::Loading);
        let is_chosen = self.is_chosen(place);
        let ring = self.ring(place, theme, window, cx);
        let ring = ring.map(|ring| ring.rounded_lg().inset(px(-5.0)));
        // Arabic letters reach lower than Latin ones.
        let author = div().text_xs().line_height(px(20.0)).truncate();
        let is_series = matches!(self.visit.page(), Some((Kind::Series, _)));
        let below = match is_series && book.volume > 0 {
            _ if self.visit.place == LENT => lent_text(book).to_string(),
            true => format!("{} {}", TEXTS.volume, book.volume),
            false => book.author.clone(),
        };
        let reason = self.reasons.get(&book.item).map(|reason| {
            let line = div().pt_1().text_xs().line_height(px(16.0));
            line.line_clamp(3).text_ellipsis().child(reason.clone())
        });
        let height = match self.reasons.is_empty() {
            true => CAPTION_HEIGHT,
            false => REASON_HEIGHT,
        };
        let is_catalogue = self.visit.is_catalogue();
        let is_known = is_catalogue && book.added > 0;
        // Which volumes are missing is seen at once.
        let is_missing = is_series && is_catalogue && !is_known;
        let mark = is_known.then(|| {
            let shelves = TEXTS.shelves();
            let shelf = shelves.iter().find(|(shelf, ..)| *shelf == book.shelf);
            let picture = shelf.map_or(icon!("check"), |(.., picture)| *picture);
            let mark = icon(picture, theme.on_accent).size(px(14.0));
            let badge = div().absolute().top_2().right_2().p_1();
            badge.rounded_full().bg(theme.accent).child(mark)
        });
        div()
            .id(place)
            .role(Role::ListBoxOption)
            .aria_label(format!("{}, {below}", book.title))
            .aria_position_in_set(place + 1)
            .aria_size_of_set(self.shown.len())
            .aria_selected(is_chosen)
            .when(is_chosen, |card| card.aria_active_descendant())
            .w(px(self.cover_width))
            .cursor_pointer()
            .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
                view.click_book(place, event, window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                    view.open_book_menu(place, event.position, window, cx);
                }),
            )
            .child(
                cover(theme, picture, &book.title, &book.author, self.cover_width)
                    .relative()
                    .when(is_missing, |cover| cover.opacity(0.45))
                    .children(mark)
                    .children(ring),
            )
            .child(
                div()
                    .h(px(height))
                    .pt_2()
                    .child(
                        div()
                            .font_family(SERIF)
                            .line_height(px(18.0))
                            .line_clamp(2)
                            .text_ellipsis()
                            .child(SharedString::from(&book.title)),
                    )
                    .child(author.text_color(theme.muted).child(below))
                    .children(reason),
            )
    }

    fn table_rows(
        &mut self,
        rows: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = Theme::of(window, cx);
        let lines = self.lines(rows);
        self.see(&lines);
        let row = |line: Line| match line {
            Line::Heading(group) => {
                let heading = self.heading(group, theme).h(px(ROW_HEIGHT)).pt_2();
                heading.into_any_element()
            }
            Line::Books(places) => {
                let row = self.table_row(places.start, theme, window, cx);
                row.into_any_element()
            }
        };
        lines.into_iter().map(row).collect()
    }

    fn table_row(
        &self,
        place: usize,
        theme: Theme,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let book = &self.shelf.books[self.shown[place]];
        let is_chosen = self.is_chosen(place);
        let ring = self.ring(place, theme, window, cx);
        let ring = ring.map(|ring| ring.rounded_md().inset_0());
        let picture = self.pictures.get(&(self.layout, book.item.clone()));
        let picture = picture.unwrap_or(&Picture::Loading);
        let small_cover = cover(theme, picture, &book.title, "", SMALL_COVER_WIDTH);
        let mut small_cover = Some(small_cover.shadow_none());

        let cells = self.table_columns(window).map(|(column, width)| {
            let is_title = column == Column::Title;
            let text = self.cell(column, book);
            div()
                .id(column.name())
                .role(Role::Cell)
                .aria_label(text.clone())
                .w(px(width))
                .flex_none()
                .pr_4()
                .flex()
                .items_center()
                .gap_3()
                .when(is_title, |cell| cell.font_family(SERIF))
                .when(!is_title, |cell| cell.text_color(theme.muted))
                .children(small_cover.take_if(|_| is_title))
                .child(div().min_w_0().truncate().child(text))
        });
        div()
            .id(place)
            .role(Role::Row)
            .aria_row_index(place + 1)
            .aria_selected(is_chosen)
            .when(is_chosen, |row| row.aria_active_descendant())
            .h(px(ROW_HEIGHT))
            .px(px(GAP - 8.0))
            .cursor_pointer()
            .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
                view.click_book(place, event, window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                    view.open_book_menu(place, event.position, window, cx);
                }),
            )
            .child(
                div()
                    .relative()
                    .size_full()
                    .px_2()
                    .flex()
                    .items_center()
                    .border_b_1()
                    .border_color(theme.hairline())
                    .when(is_chosen, |row| row.bg(theme.field).rounded_md())
                    .children(cells)
                    .children(ring),
            )
    }

    fn table_head(
        &self,
        theme: Theme,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let is_catalogue = self.visit.is_catalogue();
        let heads = self.table_columns(window).map(|(column, width)| {
            let cell = div().w(px(width)).flex_none().flex();
            let name = div().truncate().child(column.name());
            let order = column.order().filter(|_| !is_catalogue);
            let Some(order) = order else {
                return cell.items_center().h(px(28.0)).pr_4().child(name);
            };
            let is_chosen = self.sort.order == order;
            let arrow = match order.is_falling() != self.sort.is_reversed {
                true => icon!("arrow-down"),
                false => icon!("arrow-up"),
            };
            let arrow = is_chosen.then(|| icon(arrow, theme.text).size(px(14.0)));
            let head = theme
                .button(column.name(), column.name(), false)
                .role(Role::ColumnHeader)
                .aria_selected(is_chosen)
                .h(px(28.0))
                .ml(px(-10.0))
                .max_w_full()
                .gap_1()
                .when(is_chosen, |head| head.text_color(theme.text))
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.sort_by(order, window, cx);
                }))
                .child(name)
                .children(arrow);
            cell.child(head)
        });
        div()
            .mx(px(GAP - 8.0))
            .px_2()
            .pb_1()
            .flex()
            .text_xs()
            .text_color(theme.muted)
            .border_b_1()
            .border_color(theme.hairline())
            .children(heads)
    }

    /// The chosen columns and how wide they are.
    fn table_columns(
        &self,
        window: &Window,
    ) -> impl Iterator<Item = (Column, f32)> + use<'_> {
        let columns = self.settings.saved.columns.iter().copied();
        let fixed: f32 = columns.clone().filter_map(Column::fixed_width).sum();
        let parts: f32 = columns.clone().map(Column::part).sum();
        let rest = (self.middle_width(window) - 2.0 * GAP - fixed).max(0.0);
        columns.map(move |column| {
            let width = column.fixed_width();
            (column, width.unwrap_or(rest * column.part() / parts))
        })
    }

    pub fn cell(&self, column: Column, book: &Book) -> SharedString {
        let number = |number: i64| match number > 0 {
            true => number.to_string().into(),
            false => SharedString::default(),
        };
        let tags = |is_category: bool| {
            let tags = book
                .tags
                .iter()
                .filter_map(|it| self.newest.tags.get(&**it));
            let tags = tags.filter(|tag| tag.is_category() == is_category);
            let tags: Vec<_> = tags.map(|Tag { label, .. }| label.as_str()).collect();
            tags.join(", ").into()
        };
        match column {
            Column::Title => SharedString::from(&book.title),
            Column::Author => SharedString::from(&book.author),
            Column::Series if book.volume > 0 => {
                format!("{} {}", book.series, book.volume).into()
            }
            Column::Series => SharedString::from(&book.series),
            Column::Shelf if book.shelf.is_empty() => SharedString::default(),
            Column::Shelf => label(Kind::Shelf, &book.shelf),
            Column::Rating => label(Kind::Rating, &book.rating.to_string()),
            Column::Language => label(Kind::Language, book.spoken()),
            Column::Categories => tags(true),
            Column::Tags => tags(false),
            Column::Description => SharedString::from(&book.description),
            Column::Year => number(book.year),
            Column::Pages => number(book.pages),
            Column::Lists => {
                let lists = self.places.iter().filter(|it| {
                    let is_same = |list: &String| *list == it.field;
                    book.lists.iter().any(is_same)
                });
                let lists: Vec<_> = lists.map(|it| it.name.as_ref()).collect();
                lists.join(", ").into()
            }
            Column::Lent => lent_text(book),
            Column::Added if book.added > 0 => date_text(book.added).into(),
            Column::Finished if book.finished > 0 => date_text(book.finished).into(),
            Column::Added | Column::Finished => SharedString::default(),
        }
    }

    fn is_chosen(&self, place: usize) -> bool {
        match self.several {
            Some(_) => {
                let book = &self.shelf.books[self.shown[place]];
                self.selected.contains(&book.item)
            }
            None => self.place == Some(place) && self.chosen.is_some(),
        }
    }

    /// Around the chosen book, stronger while the keyboard moves it. It also remembers
    /// where that is, for a menu opened by a key.
    fn ring(
        &self,
        place: usize,
        theme: Theme,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<Div> {
        if !self.is_chosen(place) {
            return None;
        }
        let is_last = self.place == Some(place);
        let has_focus = self.books.is_focused(window) && is_last;
        let strength = if has_focus { 1.0 } else { 0.5 };
        let view = cx.entity();
        let remember = canvas(
            move |bounds, _, cx| {
                view.update(cx, |view, _| view.chosen_at = bounds.center())
            },
            |_, (), _, _| {},
        );
        let remember = is_last.then(|| remember.absolute().size_full());
        let ring = div().absolute().border_2().children(remember);
        Some(ring.border_color(theme.accent.alpha(strength)))
    }
}

/// A cover with its shadow. A book without one gets a cloth binding with its title.
pub fn cover(
    theme: Theme,
    picture: &Picture,
    title: &str,
    author: &str,
    width: f32,
) -> Div {
    let is_small = width < COVER_WIDTH / 2.0;
    let corner = px(if is_small { 2.0 } else { 4.0 });
    let binding = div()
        .flex_none()
        .w(px(width))
        .h(px(width * RATIO))
        .rounded(corner)
        .shadow(shadow(6.0));
    match picture {
        Picture::Loading => binding.bg(theme.field),
        Picture::Ready(picture) => {
            let picture = img(picture.clone()).size_full().rounded(corner);
            binding.child(picture.object_fit(ObjectFit::Cover))
        }
        Picture::Missing => {
            let binding = binding.bg(cloth(title)).text_color(rgb(ON_CLOTH));
            // Too small for text.
            if is_small {
                return binding;
            }
            let is_long = title.chars().count() > 32;
            let title = div()
                .font_family(SERIF)
                .map(|it| if is_long { it.text_sm() } else { it.text_xl() })
                .line_height(relative(1.2))
                .line_clamp(6)
                .text_ellipsis()
                .child(title.to_owned());
            let author = div()
                .text_xs()
                .line_height(px(16.0))
                .line_clamp(2)
                .text_ellipsis()
                .child(author.to_owned());
            let frame = div()
                .size_full()
                .px_1()
                .py_4()
                .flex()
                .flex_col()
                .justify_between()
                .text_center()
                .rounded_xs()
                .border_1()
                .border_color(rgb(ON_CLOTH).alpha(0.25));
            binding.p(px(6.0)).child(frame.child(title).child(author))
        }
    }
}

/// Always the same colour for the same title.
fn cloth(title: &str) -> Rgba {
    let mut hasher = DefaultHasher::new();
    title.hash(&mut hasher);
    rgb(CLOTH[hasher.finish() as usize % CLOTH.len()])
}
