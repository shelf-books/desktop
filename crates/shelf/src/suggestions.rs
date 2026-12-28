// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

//! What the search offers below it while the user types.

use crate::{
    catalogue::CATALOGUE,
    library_view::{LibraryView, TYPING_PAUSE},
    notes::NOTES,
    places::{label, picture, small_icon},
    texts::TEXTS,
    theme::{Theme, shadow},
};
use gpui::{
    Context, Div, MouseButton, Role, SharedString, Task, Window, anchored, deferred, div,
    prelude::*, px,
};
use library::Kind;
use serde_json::{Map, Value, json};

const NAMES: usize = 5;
const BOOKS: usize = 5;
const WIDTH: f32 = 360.0;

#[derive(Clone)]
enum Target {
    Page(Kind, String, Option<u32>),
    /// With its fields if it is not in the library.
    Book(String, Map<String, Value>),
    Catalogue,
}

#[derive(Clone)]
struct Suggestion {
    picture: &'static [u8],
    name: SharedString,
    detail: SharedString,
    target: Target,
}

pub struct Suggestions {
    found: Vec<Suggestion>,
    chosen: Option<usize>,
    searching: Task<()>,
}

impl Default for Suggestions {
    fn default() -> Self {
        Suggestions {
            found: Vec::new(),
            chosen: None,
            searching: Task::ready(()),
        }
    }
}

impl Suggestions {
    pub fn close(&mut self) {
        *self = Suggestions::default();
    }

    #[cfg(test)]
    pub fn count(&self) -> usize {
        self.found.len()
    }

    pub fn is_open(&self) -> bool {
        !self.found.is_empty()
    }
}

impl LibraryView {
    /// The library is always asked. shlf.bid only hears what is typed in the catalogue.
    pub fn suggest(&mut self, cx: &mut Context<Self>) {
        let query = self.search.read(cx).text().trim().to_owned();
        // Everything typed there already looks for these.
        if query.is_empty() || self.visit.index().is_some() || self.visit.place == NOTES {
            return self.suggestions.close();
        }
        let shelf = self.newest.clone();
        let covers = self.covers.clone();
        let is_catalogue = self.visit.is_catalogue() && !self.visit.is_for_you();
        self.suggestions.chosen = None;
        self.suggestions.searching = cx.spawn(async move |view, cx| {
            let typed = query.clone();
            let own = async move {
                let names = shelf.named(&typed, NAMES).into_iter();
                let names = names.map(|entry| Suggestion {
                    picture: picture(entry.kind),
                    name: label(entry.kind, &entry.label),
                    detail: TEXTS.kind(entry.kind).into(),
                    target: Target::Page(entry.kind, entry.value, entry.id),
                });
                let books = shelf.search(&typed).into_iter().take(BOOKS);
                let books = books.map(|book| {
                    let book = &shelf.books[book];
                    Suggestion {
                        picture: icon!("book-open"),
                        name: SharedString::from(&book.title),
                        detail: SharedString::from(&book.author),
                        target: Target::Book(book.item.clone(), Map::new()),
                    }
                });
                names.chain(books).collect::<Vec<_>>()
            };
            let mut found = cx.background_spawn(own).await;
            if !is_catalogue {
                found.push(Suggestion {
                    picture: icon!("search"),
                    name: TEXTS.search_catalogue.into(),
                    detail: SharedString::default(),
                    target: Target::Catalogue,
                });
            }
            let show = |found: Vec<Suggestion>, cx: &mut gpui::AsyncApp| {
                view.update(cx, |view, cx| {
                    view.suggestions.found = found;
                    cx.notify();
                })
                .ok();
            };
            show(found.clone(), cx);

            let Some(covers) = covers else { return };
            let is_offline = covers.catalogue.is_offline();
            if !is_offline && !is_catalogue {
                return;
            }
            if !is_offline {
                cx.background_executor().timer(TYPING_PAUSE).await;
            }
            let ask = async move { covers.catalogue.suggest(&query) };
            // The books below say why the catalogue does not answer.
            let others = cx.background_spawn(ask).await.unwrap_or_default();
            let known: Vec<_> = found.iter().map(|it| it.name.clone()).collect();
            let others = others.iter().filter_map(offered);
            let others: Vec<_> = others.filter(|it| !known.contains(&it.name)).collect();
            let end = found.len() - usize::from(!is_catalogue);
            found.splice(end..end, others);
            show(found, cx);
        });
    }

    /// Moves in the suggestions by one. False beyond their end.
    pub fn move_suggestion(&mut self, is_down: bool, cx: &mut Context<Self>) -> bool {
        let suggestions = &mut self.suggestions;
        let next = match (suggestions.chosen, is_down) {
            (None, true) => Some(0),
            (Some(chosen), true) => Some(chosen + 1),
            (Some(chosen), false) => chosen.checked_sub(1),
            (None, false) => None,
        };
        if next.is_some_and(|next| next >= suggestions.found.len()) {
            suggestions.close();
            return false;
        }
        suggestions.chosen = next;
        cx.notify();
        true
    }

    pub fn take_suggestion(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = self.suggestions.chosen;
        if let Some(chosen) = chosen {
            return self.open_suggestion(chosen, window, cx);
        }
        self.suggestions.close();
        cx.notify();
    }

    fn open_suggestion(
        &mut self,
        number: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(suggestion) = self.suggestions.found.get(number).cloned() else {
            return;
        };
        self.suggestions.close();
        match suggestion.target {
            Target::Page(kind, value, id) => {
                self.open_page(kind, &value, id, cx);
                window.focus(&self.books, cx);
            }
            Target::Book(item, fields) => self.open_book(item, fields, window, cx),
            Target::Catalogue => self.open_place(CATALOGUE.into(), cx),
        }
    }

    /// Shows the details of a book that may not be among those in the middle.
    pub fn open_book(
        &mut self,
        item: String,
        fields: Map<String, Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.save_details(window, cx);
        self.offered = Some((item.clone(), fields)).filter(|(_, it)| !it.is_empty());
        let shown = &self.shelf.books;
        let is_chosen = |&book: &usize| shown[book].item == item;
        self.place = self.shown.iter().position(is_chosen);
        self.chosen = Some(item);
        self.keep_chosen_visible();
        self.load_details(window, cx);
        window.focus(&self.books, cx);
    }

    /// Below the search while it has the focus.
    pub fn suggestion_list(
        &self,
        theme: Theme,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let is_shown =
            self.suggestions.is_open() && self.search.read(cx).focus.is_focused(window);
        if !is_shown {
            return None;
        }
        let rows = self.suggestions.found.iter().enumerate();
        let rows = rows.map(|(number, suggestion)| {
            let is_chosen = self.suggestions.chosen == Some(number);
            let Suggestion {
                picture,
                name,
                detail,
                ..
            } = suggestion.clone();
            div()
                .id(("suggestion", number))
                .role(Role::ListBoxOption)
                .aria_label(format!("{name}, {detail}"))
                .aria_selected(is_chosen)
                .when(is_chosen, |it| it.aria_active_descendant().bg(theme.field))
                .hover(move |it| it.bg(theme.field))
                .h(px(36.0))
                .px_2()
                .flex()
                .items_center()
                .gap_2()
                .rounded_md()
                .cursor_pointer()
                // Not at the click, because the press takes the focus from the search.
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |view, _, window, cx| {
                        cx.stop_propagation();
                        window.prevent_default();
                        view.open_suggestion(number, window, cx);
                    }),
                )
                .child(small_icon(picture, theme))
                .child(div().flex_1().min_w_0().truncate().child(name))
                .child(
                    div()
                        .max_w(px(140.0))
                        .flex_none()
                        .truncate()
                        .text_xs()
                        .text_color(theme.muted)
                        .child(detail),
                )
        });
        let list = div()
            .id("suggestions")
            .role(Role::ListBox)
            .aria_label(TEXTS.suggestions)
            .occlude()
            .w(px(WIDTH))
            .p_1()
            .rounded_lg()
            .bg(theme.page)
            .border_1()
            .border_color(theme.hairline())
            .shadow(shadow(8.0))
            .children(rows);
        let list = anchored().snap_to_window_with_margin(px(8.0)).child(list);
        let below = div().absolute().top(px(40.0)).left_0();
        Some(below.child(deferred(list).with_priority(1)))
    }
}

/// A suggestion of the catalogue.
fn offered(found: &Value) -> Option<Suggestion> {
    let id: u32 = found["id"].as_u64()?.try_into().ok()?;
    let name = found["label"].as_str()?.to_owned();
    if found["kind"] == "author" {
        return Some(Suggestion {
            picture: picture(Kind::Author),
            name: name.clone().into(),
            detail: TEXTS.author.into(),
            target: Target::Page(Kind::Author, name, Some(id)),
        });
    }
    let author = found["author"].as_str().unwrap_or_default().to_owned();
    let fields = json!({
        "title": name, "author": author, "language": found["language"],
    });
    Some(Suggestion {
        picture: icon!("globe"),
        name: name.into(),
        detail: author.into(),
        target: Target::Book(format!("work:{id}"), fields.as_object()?.clone()),
    })
}
