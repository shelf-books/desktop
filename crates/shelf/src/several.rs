// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

//! Several books at once, and the menus of books and lists.

use crate::{
    details::{labelled, parse, quiet, shelf_buttons, star_buttons, take_name},
    field::{Field, FieldEvent},
    filters::Menu,
    library_view::{LibraryView, Message},
    settings::text_button,
    texts::TEXTS,
    theme::{GAP, SERIF, Theme, icon},
};
use gpui::{
    AnyElement, ClickEvent, Context, Div, Entity, Pixels, Point, Role, Stateful,
    Subscription, Window, actions, div, prelude::*, px,
};
use library::{Book, Library, View};
use serde_json::{Map, json};
use std::collections::HashSet;

actions!(shelf, [SelectAll, EditBook, OpenMenu]);

/// The fields that change all selected books.
pub struct Several {
    inputs: [(&'static str, Entity<Field>); 3],
    tag: Entity<Field>,
    list: Entity<Field>,
    _subscriptions: Vec<Subscription>,
}

impl Several {
    fn new(window: &mut Window, cx: &mut Context<LibraryView>) -> Several {
        let mut subscriptions = Vec::new();
        let mut field = |label, hint| {
            let field = cx.new(|cx| Field::new(label, hint, Role::TextInput, window, cx));
            let save = |view: &mut LibraryView,
                        _: &Entity<Field>,
                        event: &FieldEvent,
                        window: &mut Window,
                        cx: &mut Context<LibraryView>| {
                if matches!(event, FieldEvent::Done) {
                    view.save_several(window, cx);
                }
            };
            subscriptions.push(cx.subscribe_in(&field, window, save));
            field
        };
        Several {
            inputs: [
                ("author", field(TEXTS.author, TEXTS.same_for_all)),
                ("series", field(TEXTS.series, TEXTS.same_for_all)),
                (
                    "language",
                    field(TEXTS.language_heading, TEXTS.same_for_all),
                ),
            ],
            tag: field(TEXTS.add_tag, TEXTS.add_tag),
            list: field(TEXTS.add_list, TEXTS.add_list),
            _subscriptions: subscriptions,
        }
    }
}

impl LibraryView {
    pub fn click_book(
        &mut self,
        place: usize,
        event: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.books, cx);
        let modifiers = event.modifiers();
        if modifiers.shift {
            return self.select_to(place, window, cx);
        }
        if modifiers.secondary(cx) {
            return self.toggle_selected(place, window, cx);
        }
        self.choose(place, window, cx);
        if event.click_count() == 2 {
            self.open_chosen(window, cx);
        }
    }

    fn item_at(&self, place: usize) -> Option<&String> {
        let &book = self.shown.get(place)?;
        Some(&self.shelf.books[book].item)
    }

    /// Selects all books from the last one that was chosen alone to this one.
    pub fn select_to(
        &mut self,
        place: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = self.anchor.min(place)..=self.anchor.max(place);
        let items = range.filter_map(|it| self.item_at(it).cloned());
        self.select(items.collect(), Some(place), window, cx);
    }

    pub fn select_all(
        &mut self,
        _: &SelectAll,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let books = self.shown.iter();
        let items = books.map(|&book| self.shelf.books[book].item.clone());
        self.select(items.collect(), self.place.or(Some(0)), window, cx);
    }

    fn toggle_selected(
        &mut self,
        place: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(item) = self.item_at(place).cloned() else {
            return;
        };
        let mut items = self.selected.clone();
        items.extend(self.chosen.clone().filter(|_| self.several.is_none()));
        if !items.remove(&item) {
            items.insert(item);
        }
        self.anchor = place;
        let is_left = |it: &usize| self.item_at(*it).is_some_and(|it| items.contains(it));
        let place = match is_left(&place) {
            true => Some(place),
            false => (0..self.shown.len()).find(is_left),
        };
        self.select(items, place, window, cx);
    }

    /// One book alone is the chosen one. `place` is where the keyboard goes on.
    fn select(
        &mut self,
        items: HashSet<String>,
        place: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(place) = place.filter(|_| !items.is_empty()) else {
            return self.close_details(window, cx);
        };
        if items.len() == 1 {
            return self.choose(place, window, cx);
        }
        if self.several.is_none() {
            self.save_details(window, cx);
            self.drop_details(cx);
            self.is_book_open = false;
            self.several = Some(Several::new(window, cx));
        }
        self.selected = items;
        self.place = Some(place);
        self.chosen = self.item_at(place).cloned();
        self.keep_chosen_visible();
        cx.notify();
    }

    pub fn forget_selected(&mut self) {
        self.selected.clear();
        self.several = None;
    }

    /// Nothing changes a book that is not seen.
    pub fn keep_shown_selected(&mut self, cx: &mut Context<Self>) {
        if self.several.is_none() {
            return;
        }
        let shown = self.shown.iter();
        let shown: HashSet<_> = shown.map(|&book| &self.shelf.books[book].item).collect();
        self.selected.retain(|item| shown.contains(item));
        if self.selected.is_empty() {
            self.forget_selected();
            (self.chosen, self.place) = (None, None);
        }
        cx.notify();
    }

    fn selected_books(&self) -> impl Iterator<Item = &Book> {
        let books = self.shown.iter().map(|&book| &self.shelf.books[book]);
        books.filter(|book| self.selected.contains(&book.item))
    }

    fn save_several(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(several) = &self.several else {
            return;
        };
        let mut typed = Map::new();
        let mut problem = None;
        for (name, input) in &several.inputs {
            let text = input.read(cx).text().trim().to_owned();
            if text.is_empty() {
                continue;
            }
            input.update(cx, |input, cx| input.clear(cx));
            match parse(name, &text) {
                Ok(value) => _ = typed.insert((*name).into(), value),
                Err(text) => problem = Some(text),
            }
        }
        typed.extend(take_name(&several.tag, library::tag, cx));
        typed.extend(take_name(&several.list, library::list, cx));
        if !typed.is_empty() {
            self.change(typed.into(), window, cx);
        }
        if let Some(problem) = problem {
            self.show_problem(problem, cx);
        }
    }

    /// Beside the books, instead of the details of one.
    pub fn several_page(
        &self,
        several: &Several,
        width: f32,
        theme: Theme,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let title = format!("{} {}", TEXTS.number(self.selected.len()), TEXTS.selected);
        let close = theme
            .icon_button("close", TEXTS.close, icon!("x"), false)
            .on_click(cx.listener(|view, _, window, cx| view.close_details(window, cx)));
        let compare = self.can_compare().then(|| {
            let compare = text_button(theme, "compare", TEXTS.compare);
            let compare = compare
                .on_click(cx.listener(|view, _, window, cx| view.compare(window, cx)));
            div().pt_2().flex().justify_center().child(compare)
        });
        let shelf = same(self.selected_books().map(|book| book.shelf.as_str()));
        let rating = same(self.selected_books().map(|book| book.rating));
        let heading = div()
            .id("heading")
            .role(Role::Heading)
            .aria_label(title.clone())
            .pt_5()
            .text_center()
            .font_family(SERIF)
            .text_xl();
        let inputs = several.inputs.iter();
        let inputs = inputs
            .map(|(_, input)| labelled(theme, input.read(cx).label(), input.clone()));
        let is_own = self.has_own_chosen();
        let remove = is_own.then(|| {
            let remove = theme.button("remove", TEXTS.remove, false);
            let remove = remove
                .on_click(cx.listener(|view, _, window, cx| view.remove(window, cx)));
            remove
                .child(icon(icon!("trash"), theme.muted).size(px(16.0)))
                .child(TEXTS.remove)
        });
        let add = (!is_own).then(|| {
            let add = theme.main_button("add", self.add_label());
            add.on_click(cx.listener(|view, _, window, cx| {
                view.change(json!({}), window, cx);
            }))
        });
        div()
            .id("several")
            .role(Role::Complementary)
            .aria_label(title.clone())
            .w(px(width))
            .h_full()
            .flex_none()
            .overflow_y_scroll()
            .bg(theme.side)
            .px(px(GAP))
            .py_5()
            .child(div().mr(px(-8.0)).flex().justify_end().child(close))
            .child(heading.child(title))
            .children(compare)
            .child(shelf_buttons(shelf.unwrap_or_default(), theme, cx))
            .child(star_buttons(rating, theme, cx))
            .child(div().pt_4().children(inputs))
            .child(quiet(several.tag.clone()))
            .child(quiet(several.list.clone()))
            .child(
                div()
                    .pt_4()
                    .flex()
                    .justify_center()
                    .children(remove)
                    .children(add),
            )
    }

    pub fn open_book_menu(
        &mut self,
        place: usize,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let item = self.item_at(place);
        if !item.is_some_and(|item| self.selected.contains(item)) {
            self.choose(place, window, cx);
        }
        self.open_menu_at(Menu::Books, at, window, cx);
    }

    pub fn open_menu_by_key(
        &mut self,
        _: &OpenMenu,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.chosen.is_some() && self.place.is_some() {
            self.open_menu_at(Menu::Books, self.chosen_at, window, cx);
        }
    }

    pub fn book_actions(&self, theme: Theme, cx: &Context<Self>) -> Vec<AnyElement> {
        type Do = fn(&mut LibraryView, &mut Window, &mut Context<LibraryView>);
        let action = |name: &'static str, picture: &[u8], act: Do| {
            menu_entry(theme, name, picture).on_click(cx.listener(
                move |view, _, window, cx| {
                    view.close_choice(window, cx);
                    act(view, window, cx);
                },
            ))
        };
        let book = self.place.and_then(|place| self.shown.get(place));
        let book = book.map(|&book| &self.shelf.books[book]);
        let is_single = self.several.is_none();
        let has_file = is_single && book.is_some_and(|book| book.has_file);
        let is_own = self.has_own_chosen();
        let is_for_you = self.visit.is_for_you();
        let first = [
            (
                has_file,
                TEXTS.start_reading,
                icon!("book-open"),
                Self::read as Do,
            ),
            (
                is_single,
                TEXTS.open_page,
                icon!("maximize-2"),
                |view, window, cx| view.open_book_page(true, window, cx),
            ),
            (
                is_single && is_own,
                TEXTS.edit,
                icon!("pencil-line"),
                |view, window, cx| {
                    view.edit_details(true, window, cx);
                },
            ),
            (
                !is_own,
                self.add_label(),
                icon!("plus"),
                |view, window, cx| {
                    view.change(json!({}), window, cx);
                },
            ),
            (
                is_for_you,
                TEXTS.dismiss,
                icon!("thumbs-down"),
                Self::dismiss,
            ),
        ];
        let care = [
            (
                is_own && self.can_compare(),
                TEXTS.compare,
                icon!("copy"),
                Self::compare as Do,
            ),
            (
                is_own && self.has_unknown_chosen(),
                TEXTS.recognise,
                icon!("search"),
                Self::recognise,
            ),
            (
                is_own && self.is_lent(),
                TEXTS.given_back,
                icon!("undo-2"),
                Self::give_back,
            ),
        ];
        let last = [(is_own, TEXTS.remove, icon!("trash"), Self::remove as Do)];
        let shown = |(is_shown, name, picture, act): (bool, _, _, _)| {
            is_shown.then(|| action(name, picture, act).into_any_element())
        };

        let (shelf, rating) = match (&self.several, &self.details) {
            (Some(_), _) => (
                same(self.selected_books().map(|book| book.shelf.as_str())),
                same(self.selected_books().map(|book| book.rating)),
            ),
            (None, Some(details)) => (Some(details.text("shelf")), details.rating()),
            _ => (None, None),
        };
        let shelves = TEXTS.shelves().map(|(field, name, picture)| {
            let is_there = shelf == Some(field);
            let check = icon(icon!("check"), theme.accent).size(px(16.0));
            menu_entry(theme, name, picture)
                .children(is_there.then_some(check))
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.close_choice(window, cx);
                    view.put_on(field, is_there, window, cx);
                }))
                .into_any_element()
        });
        let line = || {
            let line = div().my_1().h(px(1.0)).bg(theme.hairline());
            line.into_any_element()
        };
        let stars = star_buttons(rating, theme, cx).justify_start().px_1();
        let mut actions: Vec<_> = first.into_iter().filter_map(shown).collect();
        actions.push(line());
        actions.extend(shelves);
        actions.push(stars.into_any_element());
        actions.extend(is_own.then(line));
        actions.extend(care.into_iter().filter_map(shown));
        actions.extend(last.into_iter().filter_map(shown));
        actions
    }

    pub fn list_actions(&self, theme: Theme, cx: &Context<Self>) -> Vec<AnyElement> {
        let rename = menu_entry(theme, TEXTS.rename, icon!("pencil-line"));
        let rename = rename.on_click(cx.listener(|view, _, window, cx| {
            let list = view.places.iter().find(|it| it.field == view.menu.list);
            let name = list.map(|it| it.name.clone()).unwrap_or_default();
            view.ask_for_name(&name, window, cx);
        }));
        let delete = menu_entry(theme, TEXTS.delete_list, icon!("trash"));
        let delete = delete.on_click(cx.listener(|view, _, window, cx| {
            view.close_choice(window, cx);
            view.rename_list(None, window, cx);
            let message = Message::Undoable(TEXTS.list_deleted.into());
            view.show_for_a_moment(message, cx);
        }));
        vec![rename.into_any_element(), delete.into_any_element()]
    }

    /// For `Menus::list`, or for a new list of what is shown.
    pub fn ask_for_name(
        &mut self,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.menu.name.update(cx, |field, cx| {
            field.clear(cx);
            field.update(name, cx);
        });
        self.open_choice(Menu::Name, window, cx);
    }

    pub fn name_given(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.menu.name.read(cx).text().trim().to_owned();
        self.close_choice(window, cx);
        match self.menu.list.is_empty() {
            _ if name.is_empty() => {}
            true => self.save_view(name, window, cx),
            false => self.rename_list(Some(name), window, cx),
        }
    }

    /// Makes a list that always has what is shown now.
    fn save_view(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let view = View {
            name,
            place: self.visit.place.to_string(),
            query: self.search.read(cx).text().trim().into(),
            filter: self.visit.filter.clone(),
        };
        self.change_view(None, Some(view), window, cx);
    }

    fn change_view(
        &mut self,
        old: Option<View>,
        view: Option<View>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let item = view.as_ref().map(View::item);
        let open = self.visit.view.clone();
        let is_open = old
            .as_ref()
            .is_none_or(|old| open == Some(old.item().into()));
        let work =
            move |library: &mut Library| library.change_view(old.as_ref(), view.as_ref());
        // Not before, because a library that was read earlier does not know it yet.
        self.ask(window, cx, work, move |view, (), window, cx| {
            if is_open {
                view.visit.view = item.map(Into::into);
            }
            view.show_changes(window, cx);
            view.sync_soon(window, cx);
        });
    }

    fn rename_list(
        &mut self,
        name: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let list = self.menu.list.clone();
        let old = self.views.iter().find(|view| view.item() == list.as_ref());
        if let Some(old) = old.cloned() {
            let new = name.map(|name| View {
                name,
                ..old.clone()
            });
            return self.change_view(Some(old), new, window, cx);
        }
        if let Some(name) = name.as_ref().filter(|_| self.visit.place == list) {
            self.visit.place = library::list(name).0.into();
        }
        if let Some(name) = &name {
            self.rename_goal(&list, name, window, cx);
        }
        self.edit(window, cx, move |library| {
            library.rename_list(&list, name.as_deref())
        });
    }
}

/// The value all of them have.
fn same<T: PartialEq>(mut values: impl Iterator<Item = T>) -> Option<T> {
    let first = values.next()?;
    values.all(|it| it == first).then_some(first)
}

pub fn menu_entry(theme: Theme, name: &'static str, picture: &[u8]) -> Stateful<Div> {
    theme
        .button(name, name, false)
        .role(Role::MenuItem)
        .h(px(32.0))
        .child(icon(picture, theme.muted).size(px(16.0)))
        .child(div().flex_1().child(name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library_view::tests::{open, titles, wait};
    use gpui::{TestAppContext, VisualTestContext};

    fn shelves(view: &LibraryView) -> Vec<&str> {
        let books = view.newest.books.iter();
        books.map(|book| book.shelf.as_str()).collect()
    }

    #[gpui::test]
    fn changes_several_books_in_one_step(cx: &mut TestAppContext) {
        let (_folder, view, mut cx) = open(["Momo", "Emma", "Dune"], cx);
        let cx = &mut cx;
        cx.simulate_keystrokes("down shift-right");
        wait(&view, cx, |view| view.selected.len() == 2);
        assert!(view.read_with(cx, |view, _| view.details.is_none()));

        view.update_in(cx, |view, window, cx| {
            view.put_on("Want", false, window, cx)
        });
        wait(&view, cx, |view| shelves(view) == ["Want", "Want", ""]);
        assert_eq!(view.read_with(cx, |view, _| view.selected.len()), 2);
        cx.simulate_keystrokes(secondary!("z"));
        wait(&view, cx, |view| shelves(view) == ["", "", ""]);

        view.update_in(cx, |view, window, cx| {
            let author = view.several.as_ref().unwrap().inputs[0].1.clone();
            window.focus(&author.read(cx).focus.clone(), cx);
        });
        cx.simulate_input("Somebody");
        cx.simulate_keystrokes("enter");
        let by = |view: &LibraryView| {
            let books = view.newest.books.iter();
            books.filter(|book| book.author == "Somebody").count()
        };
        wait(&view, cx, |view| by(view) == 2);

        view.update_in(cx, |view, window, cx| window.focus(&view.books, cx));
        cx.simulate_keystrokes(secondary!("a"));
        assert_eq!(view.read_with(cx, |view, _| view.selected.len()), 3);
        cx.simulate_keystrokes("delete");
        wait(&view, cx, |view| view.newest.books.is_empty());
        assert!(view.read_with(cx, |view, _| view.several.is_none()));
        cx.simulate_keystrokes(secondary!("z"));
        wait(&view, cx, |view| view.newest.books.len() == 3);
    }

    #[gpui::test]
    fn selects_only_what_is_seen(cx: &mut TestAppContext) {
        let (_folder, view, mut cx) = open(["Momo", "Emma", "Dune"], cx);
        let cx = &mut cx;
        cx.simulate_keystrokes("down");
        cx.simulate_keystrokes(secondary!("a"));
        cx.simulate_keystrokes(secondary!("f"));
        cx.simulate_input("mo");
        wait(&view, cx, |view| {
            titles(view) == ["Momo"] && view.selected.len() == 1
        });
    }

    #[gpui::test]
    fn corrects_a_book(cx: &mut TestAppContext) {
        let (_folder, view, mut cx) = open(["Momo"], cx);
        let cx = &mut cx;
        cx.simulate_keystrokes("down");
        wait(&view, cx, |view| view.details.is_some());
        cx.simulate_keystrokes("f2");
        let write = |name: &str, text: &str, cx: &mut VisualTestContext| {
            view.update_in(cx, |view, window, cx| {
                let details = view.details.as_ref().unwrap();
                assert!(details.is_edited);
                let input = details.input(name).clone();
                window.focus(&input.read(cx).focus.clone(), cx);
            });
            cx.simulate_keystrokes(secondary!("a"));
            cx.simulate_input(text);
            cx.simulate_keystrokes("enter");
        };
        write("title", "Jim Knopf", cx);
        write("language", "Deutsch", cx);
        write("year", "1960", cx);
        write("series", "Jim Knopf", cx);
        write("volume", "1", cx);
        wait(&view, cx, |view| {
            let book = &view.newest.books[0];
            (book.title.as_str(), book.language.as_str()) == ("Jim Knopf", "de")
                && (book.year, book.volume) == (1960, 1)
        });
        write("year", "soon", cx);
        wait(&view, cx, |view| {
            matches!(view.message, Some(Message::Failed(_)))
        });
        cx.simulate_keystrokes("escape");
        assert!(!view.read_with(cx, |view, _| view.details.as_ref().unwrap().is_edited));
    }

    #[gpui::test]
    fn renames_and_deletes_a_list(cx: &mut TestAppContext) {
        let (_folder, view, mut cx) = open(["Momo", "Emma"], cx);
        let cx = &mut cx;
        cx.simulate_keystrokes("down");
        cx.simulate_keystrokes(secondary!("a"));
        let list = json!({ "list:summer": "Summer" });
        view.update_in(cx, |view, window, cx| view.change(list, window, cx));
        let names = |view: &LibraryView| {
            let lists = view
                .places
                .iter()
                .filter(|it| it.field.starts_with("list:"));
            lists.map(|it| it.name.to_string()).collect::<Vec<_>>()
        };
        wait(&view, cx, |view| names(view) == ["Summer"]);

        let rename = |name: Option<&str>, cx: &mut VisualTestContext| {
            view.update_in(cx, |view, window, cx| {
                view.menu.list = view.places.last().unwrap().field.clone();
                view.rename_list(name.map(str::to_owned), window, cx);
            });
        };
        rename(Some("Winter"), cx);
        wait(&view, cx, |view| names(view) == ["Winter"]);
        rename(None, cx);
        wait(&view, cx, |view| names(view).is_empty());
        cx.simulate_keystrokes(secondary!("z"));
        wait(&view, cx, |view| names(view) == ["Winter"]);
    }
}
