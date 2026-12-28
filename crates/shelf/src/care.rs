// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

//! Books that need care: compares those that are there twice and makes them one.

use crate::{
    books::{Column, Picture, cover},
    details::{LABEL_WIDTH, date_text, labelled},
    library_view::{LibraryView, Message},
    settings::{note, text_button},
    texts::TEXTS,
    theme::{GAP, SERIF, Theme},
};
use gpui::{
    Context, Div, Role, SharedString, Stateful, Window, div, prelude::*, px, relative,
};
use library::{Book, Library};
use serde_json::{Value, json};

pub const CARE: &str = "care";
pub const TWICE: &str = "care:twice";
pub const LENT: &str = "care:lent";
pub const REMOVED: &str = "care:removed";
/// So many fit side by side.
const COMPARED: usize = 4;
const COVER_WIDTH: f32 = 120.0;
const COLUMN_WIDTH: f32 = 240.0;
const LONGEST_TEXT: usize = 6;
/// Mostly from the catalogue, so they say little about the books of the user.
const NOT_COMPARED: [Column; 3] = [Column::Categories, Column::Tags, Column::Description];

/// Books side by side, of which one stays.
pub struct Comparison {
    books: Vec<Side>,
    /// What is known about them, a value for each book.
    rows: Vec<(&'static str, Vec<SharedString>)>,
}

struct Side {
    item: String,
    title: String,
    author: String,
    cover: Picture,
}

impl LibraryView {
    /// The chosen book and those it is probably the same as, or the selected books.
    fn compared_books(&self) -> Vec<&Book> {
        let books = self.newest.books.iter();
        if self.selected.len() > COMPARED {
            return Vec::new();
        }
        if self.several.is_some() {
            return books
                .filter(|it| self.selected.contains(&it.item))
                .collect();
        }
        let is_chosen = |it: &&Book| Some(&it.item) == self.chosen.as_ref();
        let twin = books.clone().find(is_chosen).map_or(0, |it| it.twin);
        let twins = books.filter(|it| twin > 0 && it.twin == twin);
        twins.take(COMPARED).collect()
    }

    pub fn can_compare(&self) -> bool {
        (2..=COMPARED).contains(&self.compared_books().len())
    }

    pub fn compare(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_compare() {
            return;
        }
        self.save_details(window, cx);
        let books = self.compared_books();
        let sides = books.iter().map(|book| Side {
            item: book.item.clone(),
            title: book.title.clone(),
            author: book.author.clone(),
            cover: Picture::Loading,
        });
        let sides: Vec<_> = sides.collect();
        let languages: Vec<_> = books.iter().map(|it| it.language.clone()).collect();
        let columns = Column::ALL.into_iter();
        let columns = columns.filter(|it| !NOT_COMPARED.contains(it));
        let rows = columns.map(|column| {
            let cells = books.iter().map(|book| self.cell(column, book));
            (column.name(), cells.collect::<Vec<_>>())
        });
        let rows: Vec<_> = rows.collect();
        let items: Vec<_> = sides.iter().map(|it| it.item.clone()).collect();
        let work = move |library: &mut Library| {
            let books = items.iter().map(|item| more_about(library, item));
            books.collect::<anyhow::Result<Vec<_>>>()
        };
        self.ask(window, cx, work, move |view, more, window, cx| {
            let names = [TEXTS.file, TEXTS.marks, TEXTS.notes, TEXTS.review];
            let more = names.into_iter().enumerate().map(|(row, name)| {
                (name, more.iter().map(|it| it[row].clone()).collect())
            });
            let mut rows: Vec<_> = rows.into_iter().chain(more).collect();
            rows.retain(|(_, cells)| cells.iter().any(|it| !it.is_empty()));
            let books = sides;
            view.compared = Some(Comparison { books, rows });
            window.focus(&view.books, cx);
            for (side, language) in languages.iter().enumerate() {
                view.load_compared_cover(side, language, window, cx);
            }
            cx.notify();
        });
    }

    fn load_compared_cover(
        &self,
        side: usize,
        language: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(covers), Some(compared)) = (self.covers.clone(), &self.compared) else {
            return;
        };
        let (item, language) = (compared.books[side].item.clone(), language.to_owned());
        let width = COVER_WIDTH * window.scale_factor();
        cx.spawn(async move |view, cx| {
            let book = item.clone();
            let load = async move { covers.load(&book, &language, width).ok() };
            let cover = cx.background_spawn(load).await;
            view.update(cx, |view, cx| {
                let books = view.compared.iter_mut().flat_map(|it| &mut it.books);
                if let Some(side) = books.into_iter().find(|it| it.item == item) {
                    side.cover = cover.map_or(Picture::Missing, Picture::Ready);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// False if there was none.
    pub fn close_comparison(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(compared) = self.compared.take() else {
            return false;
        };
        for side in compared.books {
            if let Picture::Ready(cover) = side.cover {
                cx.drop_image(cover, None);
            }
        }
        cx.notify();
        true
    }

    /// Makes all compared books this one.
    fn keep_one(&mut self, item: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(compared) = &self.compared else {
            return;
        };
        let books = compared.books.iter().map(|it| it.item.clone());
        let others: Vec<_> = books.filter(|it| *it != item).collect();
        self.close_comparison(cx);
        self.forget_selected();
        self.chosen = Some(item.clone());
        window.focus(&self.books, cx);
        self.edit(window, cx, move |library| library.merge(&others, &item));
        self.show_for_a_moment(Message::Undoable(TEXTS.merged.into()), cx);
    }

    pub fn comparison(
        &self,
        compared: &Comparison,
        theme: Theme,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let share = relative(1.0 / compared.books.len() as f32);
        let column = || div().w(share).flex_none().min_w_0().pr_4();
        let heads = compared.books.iter().enumerate().map(|(number, side)| {
            let item = side.item.clone();
            let id = SharedString::from(format!("keep {number}"));
            let keep = text_button(theme, id, TEXTS.keep)
                .aria_label(format!("{}: {}, {}", TEXTS.keep, side.title, number + 1))
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.keep_one(item.clone(), window, cx);
                }));
            let picture =
                cover(theme, &side.cover, &side.title, &side.author, COVER_WIDTH);
            column()
                .child(picture)
                .child(div().pt_3().ml(px(-10.0)).flex().child(keep))
        });
        let rows = compared.rows.iter().map(|(name, cells)| {
            let is_same = cells.iter().all(|it| *it == cells[0]);
            let cells = cells.iter().map(|text| {
                let text = div().line_clamp(LONGEST_TEXT).child(text.clone());
                column().child(text.text_ellipsis())
            });
            // What differs stands out.
            let cells = div().flex_1().min_w_0().flex().children(cells);
            let cells = cells.when(is_same, |it| it.text_color(theme.muted));
            let label = div().w(px(LABEL_WIDTH)).flex_none().text_color(theme.muted);
            let row = div().py_2().flex().child(label.child(*name)).child(cells);
            row.border_t_1().border_color(theme.hairline())
        });
        let labels = compared.rows.iter().map(|(name, cells)| {
            let values: Vec<_> = cells.iter().map(|it| it.as_ref()).collect();
            format!("{name}: {}", values.join(" / "))
        });
        let label = labels.collect::<Vec<_>>().join(". ");
        let table = div().id("compared").role(Role::Paragraph).aria_label(label);
        let title = div()
            .id("heading")
            .role(Role::Heading)
            .aria_label(TEXTS.compare)
            .font_family(SERIF)
            .text_size(px(28.0))
            .line_height(px(36.0))
            .child(TEXTS.compare);
        let width = COLUMN_WIDTH * compared.books.len() as f32 + LABEL_WIDTH;
        let content = div()
            .max_w(px(width))
            .child(title)
            .child(note(theme, TEXTS.compare_note).pt_1().pb_5())
            .child(labelled(theme, "", div().flex().children(heads)).pb_4())
            .child(table.children(rows));
        div()
            .id("comparison")
            .role(Role::Main)
            .aria_label(TEXTS.compare)
            .track_focus(&self.books)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(GAP))
            .pt_3()
            .pb(px(2.0 * GAP))
            .child(content)
    }

    pub fn is_lent(&self) -> bool {
        let items = self.items();
        let mut books = self.newest.books.iter();
        books.any(|it| !it.lent_to.is_empty() && items.contains(&it.item))
    }

    pub fn give_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.change(json!({ "lentTo": null, "lentOn": null }), window, cx);
    }

    /// Whether the catalogue did not know all chosen books when they were added.
    pub fn has_unknown_chosen(&self) -> bool {
        let items = self.items();
        !items.is_empty() && items.iter().all(|it| it.starts_with("book:"))
    }

    pub fn recognise(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.save_details(window, cx);
        let items = self.items();
        self.work(TEXTS.searching, window, cx, move |library, covers, _| {
            let find = |isbn: &str, title: &str, author: &str| {
                covers.catalogue.find(isbn, title, author)
            };
            let count = library.recognise(&items, &find)?;
            let text = format!("{count} / {} {}", items.len(), TEXTS.recognised);
            Ok(Some(Message::Done(text.into())))
        });
    }
}

/// Its file, how many marks it has, its notes and its review.
fn more_about(library: &Library, item: &str) -> anyhow::Result<[SharedString; 4]> {
    let book = library.store.item(item)?;
    let text = |name: &str| {
        let text = book.get(name).and_then(Value::as_str).unwrap_or_default();
        SharedString::from(text.to_owned())
    };
    let kind = match (book.contains_key("file"), text("fileType")) {
        (true, kind) if kind.is_empty() => TEXTS.file.into(),
        (_, kind) => kind.to_uppercase().into(),
    };
    let marks = ["highlight", "bookmark"].map(|kind| library.marks(kind, item));
    let [highlights, bookmarks] = marks;
    let marks = match highlights?.len() + bookmarks?.len() {
        0 => SharedString::default(),
        count => count.to_string().into(),
    };
    Ok([kind, marks, text("notes"), text("review")])
}

/// Who has a book and since when.
pub fn lent_text(book: &Book) -> SharedString {
    match book.lent_on > 0 {
        _ if book.lent_to.is_empty() => SharedString::default(),
        true => format!("{} · {}", book.lent_to, date_text(book.lent_on)).into(),
        false => SharedString::from(&book.lent_to),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library_view::tests::{open, titles, wait};
    use gpui::{Entity, TestAppContext, VisualTestContext};
    use library::Kind;

    fn go(view: &Entity<LibraryView>, place: &'static str, cx: &mut VisualTestContext) {
        view.update_in(cx, |view, window, cx| {
            view.open_place(place.into(), cx);
            window.focus(&view.books, cx);
        });
    }

    #[gpui::test]
    fn makes_two_books_one_by_keyboard(cx: &mut TestAppContext) {
        let (_folder, view, mut cx) = open(["Momo", "Emma", "momo"], cx);
        let cx = &mut cx;
        go(&view, CARE, cx);
        wait(&view, cx, |view| {
            view.values.first().is_some_and(|it| it.value == "twice")
        });
        cx.simulate_keystrokes("down enter");
        wait(&view, cx, |view| titles(view) == ["momo", "Momo"]);
        cx.simulate_keystrokes("down enter");
        wait(&view, cx, |view| view.compared.is_some());
        cx.simulate_keystrokes("escape");
        assert!(view.read_with(cx, |view, _| view.compared.is_none()));

        cx.simulate_keystrokes("enter");
        wait(&view, cx, |view| view.compared.is_some());
        view.update_in(cx, |view, window, cx| {
            view.keep_one("book:0".into(), window, cx);
        });
        wait(&view, cx, |view| view.newest.books.len() == 2);
        wait(&view, cx, |view| {
            view.details.as_ref().is_some_and(|it| it.item == "book:0")
        });
        cx.simulate_keystrokes(secondary!("z"));
        wait(&view, cx, |view| view.newest.books.len() == 3);
    }

    #[gpui::test]
    fn brings_removed_books_back(cx: &mut TestAppContext) {
        let (_folder, view, mut cx) = open(["Momo", "Emma", "Dune"], cx);
        let cx = &mut cx;
        cx.simulate_keystrokes("down");
        cx.simulate_keystrokes(secondary!("a"));
        cx.simulate_keystrokes("delete");
        wait(&view, cx, |view| view.newest.books.is_empty());

        go(&view, REMOVED, cx);
        wait(&view, cx, |view| titles(view) == ["Dune", "Emma", "Momo"]);
        cx.simulate_keystrokes("down");
        wait(&view, cx, |view| view.details.is_some());
        cx.simulate_keystrokes("delete");
        let back = |view: &Entity<LibraryView>, cx: &mut VisualTestContext| {
            view.update_in(cx, |view, window, cx| view.change(json!({}), window, cx));
        };
        back(&view, cx);
        wait(&view, cx, |view| titles(view) == ["Emma", "Momo"]);
        let added = view.read_with(cx, |view, _| view.newest.books[0].added);
        assert_eq!(added, 2, "as it was before");

        cx.simulate_keystrokes("down");
        cx.simulate_keystrokes(secondary!("a"));
        back(&view, cx);
        wait(&view, cx, |view| view.newest.books.len() == 3);
    }

    #[gpui::test]
    fn lends_a_book_and_gets_it_back(cx: &mut TestAppContext) {
        let (_folder, view, mut cx) = open(["Momo", "Emma"], cx);
        let cx = &mut cx;
        cx.simulate_keystrokes("down");
        wait(&view, cx, |view| view.details.is_some());
        view.update_in(cx, |view, window, cx| {
            let input = view.details.as_ref().unwrap().input("lentTo").clone();
            window.focus(&input.read(cx).focus.clone(), cx);
        });
        cx.simulate_input("Kim");
        cx.simulate_keystrokes("enter");
        go(&view, LENT, cx);
        wait(&view, cx, |view| titles(view) == ["Emma"]);
        let name = view.read_with(cx, |view, _| view.place_name());
        assert_eq!(name, crate::places::label(Kind::Care, "lent"));
        let book = |view: &LibraryView| {
            let book = &view.newest.books[0];
            (book.lent_to.clone(), book.lent_on > 0)
        };
        let lent = view.read_with(cx, |view, _| book(view));
        assert_eq!(lent, ("Kim".into(), true));

        view.update_in(cx, LibraryView::give_back);
        wait(&view, cx, |view| book(view) == (String::new(), false));
        wait(&view, cx, |view| view.shown.is_empty());
    }
}
