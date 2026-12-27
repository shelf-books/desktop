// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use crate::books::{self, Library};
use crate::measure::Measurement;
use gpui::{
    AnyElement, Context, FocusHandle, FontWeight, KeyDownEvent, ObjectFit, RenderImage,
    Role, ScrollStrategy, SharedString, UniformListScrollHandle, Window, div, img,
    prelude::*, px, rgb, uniform_list,
};
use std::{collections::HashMap, ops::Range, sync::Arc};

const COVER_WIDTH: f32 = 136.0;
const COVER_HEIGHT: f32 = 204.0;
const GAP: f32 = 24.0;
const RAIL_WIDTH: f32 = 96.0;

const PAGES: [(&str, &str); 3] = [
    (
        "Deutsch",
        "Als der Regen aufhörte, öffnete die Bibliothekarin das große Fenster. Draußen \
         roch es nach nasser Erde, und irgendwo läutete eine Glocke. Sie nahm das älteste \
         Buch aus dem Regal, blies den Staub vom Rücken und begann zu lesen.",
    ),
    (
        "العربية",
        "عندما توقف المطر، فتحت أمينة المكتبة النافذة الكبيرة. كانت رائحة الأرض المبللة تملأ \
         الهواء، وفي مكان ما كان جرس يدق. أخذت أقدم كتاب من الرف (طبعة 1923)، ونفخت الغبار \
         عنه، ثم بدأت تقرأ.",
    ),
    (
        "日本語",
        "雨がやむと、司書は大きな窓を開けた。外は濡れた土の匂いがして、どこかで鐘が鳴って\
         いた。彼女は棚からいちばん古い本を取り出し、背表紙のほこりを吹き払って、静かに読み\
         始めた。",
    ),
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum View {
    Covers,
    Table,
    Read,
}

pub struct Shelf {
    pub library: Library,
    pub view: View,
    pub scroll: UniformListScrollHandle,
    pub measurement: Option<Measurement>,
    pub focus: FocusHandle,
    shown: Vec<usize>,
    query: String,
    covers: HashMap<usize, Option<Arc<RenderImage>>>,
}

impl Shelf {
    pub fn new(
        library: Library,
        measurement: Option<Measurement>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            shown: (0..library.books.len()).collect(),
            library,
            view: View::Covers,
            scroll: UniformListScrollHandle::new(),
            measurement,
            focus: cx.focus_handle(),
            query: String::new(),
            covers: HashMap::new(),
        }
    }

    pub fn show(&mut self, view: View, cx: &mut Context<Self>) {
        self.view = view;
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }

    fn typed(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        match key.key.as_str() {
            "backspace" => drop(self.query.pop()),
            "escape" => self.query.clear(),
            _ if key.modifiers.control || key.modifiers.platform => return,
            _ => match &key.key_char {
                Some(text) => self.query.push_str(text),
                None => return,
            },
        }
        self.shown = self.library.search(&self.query);
        let view = if self.view == View::Table {
            View::Table
        } else {
            View::Covers
        };
        self.show(view, cx);
    }

    fn load_covers(&mut self, numbers: Vec<usize>, scale: f32, cx: &mut Context<Self>) {
        let missing: Vec<_> = numbers
            .into_iter()
            .filter(|number| !self.covers.contains_key(number))
            .collect();
        if missing.is_empty() {
            return;
        }
        self.covers
            .extend(missing.iter().map(|&number| (number, None)));

        let [width, height] =
            [COVER_WIDTH, COVER_HEIGHT].map(|side| (side * scale).ceil() as u32);
        cx.spawn(async move |shelf, cx| {
            let loaded = cx
                .background_executor()
                .spawn(async move {
                    missing
                        .into_iter()
                        .map(|n| (n, Some(books::cover(n, width, height))))
                        .collect::<Vec<_>>()
                })
                .await;
            shelf.update(cx, |shelf, cx| {
                shelf.covers.extend(loaded);
                cx.notify();
            })
        })
        .detach();
    }

    fn drop_distant_covers(&mut self, visible: &Range<usize>, window: &mut Window) {
        let screen = visible.len();
        if self.covers.len() <= 4 * screen {
            return;
        }
        let near = visible.start.saturating_sub(screen)..visible.end + screen;
        let kept: std::collections::HashSet<_> =
            near.filter_map(|place| self.shown.get(place)).collect();
        self.covers.retain(|number, cover| {
            let keep = cover.is_none() || kept.contains(number);
            if !keep && let Some(cover) = cover.take() {
                window.drop_image(cover).ok();
            }
            keep
        });
    }

    fn cover_rows(
        &mut self,
        rows: Range<usize>,
        columns: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let visible = rows.start * columns..(rows.end * columns).min(self.shown.len());
        self.drop_distant_covers(&visible, window);
        rows.map(|row| {
            let places = row * columns..((row + 1) * columns).min(self.shown.len());
            self.load_covers(
                self.shown[places.clone()].to_vec(),
                window.scale_factor(),
                cx,
            );
            div()
                .flex()
                .gap(px(GAP))
                .px(px(GAP))
                .pb(px(GAP))
                .children(places.map(|place| self.cover_card(place)))
                .into_any_element()
        })
        .collect()
    }

    fn cover_card(&self, place: usize) -> impl IntoElement + use<> {
        let number = self.shown[place];
        let book = &self.library.books[number];
        let cover = self.covers.get(&number).cloned().flatten();
        div()
            .id(number)
            .role(Role::ListItem)
            .aria_label(format!("{}, {}", book.title, book.author))
            .aria_position_in_set(place + 1)
            .aria_size_of_set(self.shown.len())
            .w(px(COVER_WIDTH))
            .child(
                div()
                    .h(px(COVER_HEIGHT))
                    .rounded_md()
                    .overflow_hidden()
                    .bg(rgb(0xe8dfd6))
                    .children(cover.map(|cover| {
                        img(cover)
                            .size_full()
                            .rounded_md()
                            .object_fit(ObjectFit::Cover)
                    })),
            )
            .child(div().pt_2().text_sm().truncate().child(book.title.clone()))
            .child(div().text_xs().text_color(rgb(0x8a7a70)).child(book.author))
    }

    fn table_rows(&self, rows: Range<usize>) -> Vec<AnyElement> {
        rows.map(|place| {
            let book = &self.library.books[self.shown[place]];
            let year = SharedString::from(book.year.to_string());
            let cell = |id: &'static str, text: SharedString| {
                div()
                    .id(id)
                    .role(Role::Cell)
                    .aria_label(text.clone())
                    .truncate()
                    .child(text)
            };
            div()
                .id(place)
                .role(Role::Row)
                .aria_row_index(place + 1)
                .w_full()
                .flex()
                .items_center()
                .h(px(32.0))
                .px(px(GAP))
                .text_sm()
                .when(place % 2 == 1, |row| row.bg(rgb(0xf6f0ea)))
                .child(cell("title", book.title.clone()).w_1_2())
                .child(cell("author", book.author.into()).w_1_3())
                .child(cell("year", year))
                .into_any_element()
        })
        .collect()
    }

    fn library(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        if self.view == View::Table {
            let table = uniform_list(
                "rows",
                self.shown.len(),
                cx.processor(|shelf, rows, _, _| shelf.table_rows(rows)),
            )
            .track_scroll(&self.scroll)
            .size_full();
            return div()
                .id("table")
                .role(Role::Table)
                .aria_row_count(self.shown.len())
                .flex_1()
                .min_h_0()
                .child(table)
                .into_any_element();
        }

        let width = f32::from(window.viewport_size().width) - RAIL_WIDTH - GAP;
        let columns = ((width / (COVER_WIDTH + GAP)) as usize).max(1);
        let covers = uniform_list(
            "cover-rows",
            self.shown.len().div_ceil(columns),
            cx.processor(move |shelf, rows, window, cx| {
                shelf.cover_rows(rows, columns, window, cx)
            }),
        )
        .track_scroll(&self.scroll)
        .size_full();
        div()
            .id("covers")
            .role(Role::List)
            .flex_1()
            .min_h_0()
            .child(covers)
            .into_any_element()
    }

    fn pages(&self) -> AnyElement {
        div()
            .flex()
            .flex_1()
            .gap(px(2.0 * GAP))
            .p(px(2.0 * GAP))
            .children(PAGES.map(|(language, text)| {
                div()
                    .id(language)
                    .role(Role::Article)
                    .aria_label(text)
                    .flex_1()
                    .min_w_0()
                    .text_lg()
                    .line_height(px(32.0))
                    .when(language == "العربية", |page| page.text_right())
                    .child(div().pb_4().font_weight(FontWeight::BOLD).child(language))
                    .child(text)
            }))
            .into_any_element()
    }

    fn rail_button(
        &self,
        view: View,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let label = format!("{view:?}");
        div()
            .id(SharedString::from(label.clone()))
            .role(Role::Button)
            .aria_label(label.clone())
            .aria_selected(self.view == view)
            .focusable()
            .tab_stop(true)
            .px_3()
            .py_2()
            .rounded_md()
            .cursor_pointer()
            .when(self.view == view, |button| button.bg(rgb(0xe8dfd6)))
            .on_click(cx.listener(move |shelf, _, _, cx| shelf.show(view, cx)))
            .child(label)
    }

    fn search_field(&self) -> impl IntoElement + use<> {
        let count = SharedString::from(self.shown.len().to_string());
        div()
            .id("search")
            .role(Role::SearchInput)
            .aria_label("Search")
            .aria_value(self.query.clone())
            .track_focus(&self.focus)
            .flex()
            .justify_between()
            .m(px(GAP))
            .px_4()
            .py_2()
            .rounded_lg()
            .bg(rgb(0xf3ebe4))
            .child(if self.query.is_empty() {
                div().text_color(rgb(0x8a7a70)).child("Search")
            } else {
                div().child(self.query.clone())
            })
            .child(div().text_color(rgb(0x8a7a70)).child(count))
    }
}

impl Render for Shelf {
    fn render(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let content = match self.view {
            View::Read => self.pages(),
            _ => self.library(window, cx),
        };
        div()
            .size_full()
            .flex()
            .bg(rgb(0xfffbf7))
            .text_color(rgb(0x3a2a22))
            .on_key_down(cx.listener(Self::typed))
            .child(
                div()
                    .w(px(RAIL_WIDTH))
                    .p_2()
                    .pt(px(GAP))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .bg(rgb(0xf6f0ea))
                    .children(
                        [View::Covers, View::Table, View::Read]
                            .map(|view| self.rail_button(view, cx)),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(self.search_field())
                    .child(content),
            )
    }
}
