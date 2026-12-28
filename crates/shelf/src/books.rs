// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

//! The books in the middle of the window, as covers or as a table.

use crate::{
    catalogue::CATALOGUE,
    covers::RATIO,
    details::{DETAILS_WIDTH, date_text},
    library_view::{Add, LibraryView, SIDEBAR_WIDTH},
    texts::TEXTS,
    theme::{GAP, SERIF, Theme, icon, shadow},
};
use gpui::{
    AnyElement, ClickEvent, Context, Div, ObjectFit, RenderImage, Rgba, Role,
    SharedString, Window, canvas, div, img, linear_color_stop, linear_gradient,
    prelude::*, px, relative, rgb, uniform_list,
};
use library::{Book, Order};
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
const SMALL_COVER_WIDTH: f32 = 18.0;
const ROW_HEIGHT: f32 = 36.0;

/// For books without a cover. The text on them is `ON_CLOTH`.
const CLOTH: [u32; 6] = [0x5d3b3a, 0x39504a, 0x3d4a63, 0x6a5232, 0x574560, 0x4c5638];
const ON_CLOTH: u32 = 0xf3e9d8;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Layout {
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
        let is_catalogue = self.open_place == CATALOGUE;
        let list = match self.layout {
            Layout::Table => uniform_list(
                "rows",
                self.shown.len(),
                cx.processor(|view, rows, window, cx| view.table_rows(rows, window, cx)),
            ),
            Layout::Covers => {
                self.arrange(window);
                uniform_list(
                    "covers",
                    self.shown.len().div_ceil(self.columns),
                    cx.processor(|view, rows, window, cx| {
                        view.cover_rows(rows, window, cx)
                    }),
                )
                // Room for the ring around a chosen cover.
                .pt_2()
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
            .child(list.track_scroll(&self.scroll).size_full());
        let offset = self.scroll.0.borrow().base_handle.offset();
        let is_scrolled = offset.y < px(0.0);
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
            .when(is_table && !is_catalogue, |it| {
                it.child(self.table_head(theme, cx))
            })
            .child(list)
            .when(!is_table && is_scrolled, |it| it.child(fade))
            .child(load_covers)
    }

    fn no_books(&self, theme: Theme, cx: &Context<Self>) -> Div {
        // With the focus, or else no shortcut would work.
        let middle = div().track_focus(&self.books).flex_1();
        let middle = middle.px(px(GAP)).text_color(theme.muted);
        if self.open_place == CATALOGUE {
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
        let has_details = self.details.is_some();
        let details = if has_details { DETAILS_WIDTH } else { 0.0 };
        let window_width = f32::from(window.viewport_size().width);
        let width = window_width - SIDEBAR_WIDTH - details - GAP;
        let columns = (width / (COVER_WIDTH + GAP)).round().max(1.0);
        self.cover_width = width / columns - GAP;
        if columns as usize != self.columns {
            self.columns = columns as usize;
            self.keep_chosen_visible();
        }
    }

    fn cover_rows(
        &mut self,
        rows: Range<usize>,
        window: &Window,
        cx: &Context<Self>,
    ) -> Vec<Div> {
        let places = |rows: Range<usize>| {
            let end = (rows.end * self.columns).min(self.shown.len());
            rows.start * self.columns..end
        };
        let visible = places(rows.clone());
        let rows: Vec<_> = rows.map(|row| places(row..row + 1)).collect();
        self.visible = visible;

        let theme = Theme::of(window, cx);
        let row = |places: Range<usize>| {
            let cards = places.map(|place| self.cover_card(place, theme, window, cx));
            div().flex().gap(px(GAP)).px(px(GAP)).children(cards)
        };
        rows.into_iter().map(row).collect()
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
        let ring =
            is_chosen.then(|| self.ring(theme, window).rounded_lg().inset(px(-5.0)));
        // Arabic letters reach lower than Latin ones.
        let author = div().text_xs().line_height(px(20.0)).truncate();
        div()
            .id(place)
            .role(Role::ListBoxOption)
            .aria_label(format!("{}, {}", book.title, book.author))
            .aria_position_in_set(place + 1)
            .aria_size_of_set(self.shown.len())
            .aria_selected(is_chosen)
            .when(is_chosen, |card| card.aria_active_descendant())
            .w(px(self.cover_width))
            .cursor_pointer()
            .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
                window.focus(&view.books, cx);
                view.choose(place, window, cx);
                if event.click_count() == 2 {
                    view.read(window, cx);
                }
            }))
            .child(
                cover(theme, picture, &book.title, &book.author, self.cover_width)
                    .relative()
                    .children(ring),
            )
            .child(
                div()
                    .h(px(CAPTION_HEIGHT))
                    .pt_2()
                    .child(
                        div()
                            .font_family(SERIF)
                            .line_height(px(18.0))
                            .line_clamp(2)
                            .text_ellipsis()
                            .child(SharedString::from(&book.title)),
                    )
                    .child(author.text_color(theme.muted).child(book.author.clone())),
            )
    }

    /// Around the chosen book, stronger while the keyboard moves it.
    fn ring(&self, theme: Theme, window: &Window) -> Div {
        let has_focus = self.books.is_focused(window);
        let strength = if has_focus { 1.0 } else { 0.5 };
        let ring = div().absolute().border_2();
        ring.border_color(theme.accent.alpha(strength))
    }

    fn table_rows(
        &mut self,
        rows: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        self.visible = rows.clone();
        let theme = Theme::of(window, cx);
        rows.map(|place| self.table_row(place, theme, window, cx).into_any_element())
            .collect()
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
        let ring = is_chosen.then(|| self.ring(theme, window).rounded_md().inset_0());
        let picture = self.pictures.get(&(self.layout, book.item.clone()));
        let picture = picture.unwrap_or(&Picture::Loading);
        let small_cover = cover(theme, picture, &book.title, "", SMALL_COVER_WIDTH);
        let mut small_cover = Some(small_cover.shadow_none());

        let cells = cells(book).into_iter().zip(columns());
        let cells = cells.map(|(text, (order, label, width))| {
            let is_title = order == Order::Title;
            div()
                .id(label)
                .role(Role::Cell)
                .aria_label(text.clone())
                .w(relative(width))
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
                window.focus(&view.books, cx);
                view.choose(place, window, cx);
                if event.click_count() == 2 {
                    view.read(window, cx);
                }
            }))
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

    fn table_head(&self, theme: Theme, cx: &Context<Self>) -> impl IntoElement + use<> {
        let heads = columns().map(|(order, label, width)| {
            let is_chosen = self.order == order;
            let arrow = match order {
                Order::Added => icon!("arrow-down"),
                _ => icon!("arrow-up"),
            };
            let arrow = is_chosen.then(|| icon(arrow, theme.text).size(px(14.0)));
            let name = theme
                .button(label, label, false)
                .role(Role::ColumnHeader)
                .aria_selected(is_chosen)
                .h(px(28.0))
                .ml(px(-10.0))
                .gap_1()
                .when(is_chosen, |head| head.text_color(theme.text))
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.sort_by(order, window, cx);
                }))
                .child(label)
                .children(arrow);
            div().w(relative(width)).flex().child(name)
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

    fn is_chosen(&self, place: usize) -> bool {
        self.place == Some(place) && self.chosen.is_some()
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

/// The order a column sorts by, its name and its part of the width.
fn columns() -> [(Order, &'static str, f32); 4] {
    [
        (Order::Title, TEXTS.title, 0.42),
        (Order::Author, TEXTS.author, 0.26),
        (Order::Shelf, TEXTS.shelf, 0.17),
        (Order::Added, TEXTS.added, 0.15),
    ]
}

fn cells(book: &Book) -> [SharedString; 4] {
    let shelves = TEXTS.shelves();
    let shelf = shelves.iter().find(|(shelf, ..)| *shelf == book.shelf);
    let added = (book.added > 0).then(|| date_text(book.added));
    [
        SharedString::from(&book.title),
        SharedString::from(&book.author),
        shelf.map_or("", |(_, name, _)| name).into(),
        added.unwrap_or_default().into(),
    ]
}
