// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

//! The row above the books, with its menus for filters, the order and the columns.

use crate::{
    books::{Column, Layout},
    field::{Field, FieldEvent},
    library_view::LibraryView,
    places::label,
    texts::TEXTS,
    theme::{GAP, Theme, icon, shadow},
};
use gpui::{
    AnyElement, ClickEvent, Context, Div, Entity, FocusHandle, Pixels, Point, Role,
    SharedString, Stateful, Task, Window, anchored, deferred, div, point, prelude::*, px,
};
use library::{Entry, Kind};
use std::collections::BTreeSet;

const MENU_WIDTH: f32 = 264.0;
/// More are found by typing.
const SHOWN: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Menu {
    /// What to filter by.
    Kinds,
    Filter(Kind),
    Sort,
    Columns,
    /// What can be done with the chosen books.
    Books,
    /// What can be done with `Menus::list`.
    List,
    /// For the new name of `Menus::list`.
    Name,
    /// What to have a goal for.
    Goals,
    /// Of the goal for `Menus::list`.
    Amount,
}

pub struct Menus {
    pub open: Option<Menu>,
    /// Where it is, unless it is below its button.
    pub at: Option<Point<Pixels>>,
    pub list: SharedString,
    pub name: Entity<Field>,
    /// Of the kind that is open.
    values: Vec<Entry>,
    search: Entity<Field>,
    focus: FocusHandle,
    loading: Task<()>,
}

impl Menus {
    pub fn new(window: &mut Window, cx: &mut Context<LibraryView>) -> Menus {
        let search = cx.new(|cx| {
            Field::new(TEXTS.search, TEXTS.search, Role::SearchInput, window, cx)
        });
        let typed = |_: &mut LibraryView,
                     _: Entity<Field>,
                     event: &FieldEvent,
                     cx: &mut Context<LibraryView>| {
            if matches!(event, FieldEvent::Changed) {
                cx.notify();
            }
        };
        cx.subscribe(&search, typed).detach();
        let role = Role::TextInput;
        let name = cx.new(|cx| Field::new(TEXTS.name, TEXTS.name, role, window, cx));
        let named = |view: &mut LibraryView,
                     _: &Entity<Field>,
                     event: &FieldEvent,
                     window: &mut Window,
                     cx: &mut Context<LibraryView>| {
            let is_open = view.menu.open == Some(Menu::Name);
            if is_open && matches!(event, FieldEvent::Done) {
                view.name_given(window, cx);
            }
        };
        cx.subscribe_in(&name, window, named).detach();
        Menus {
            open: None,
            at: None,
            list: SharedString::default(),
            name,
            values: Vec::new(),
            search,
            focus: cx.focus_handle(),
            loading: Task::ready(()),
        }
    }

    pub fn close(&mut self) {
        self.open = None;
    }
}

impl LibraryView {
    pub fn open_choice(
        &mut self,
        menu: Menu,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.menu.open = Some(menu);
        use Menu::{Amount, Books, Goals, List, Name};
        if !matches!(menu, Books | List | Name | Goals | Amount) {
            self.menu.at = None;
        }
        self.menu.search.update(cx, |search, cx| search.clear(cx));
        let focus = match menu {
            Menu::Filter(kind) => {
                self.menu.values.clear();
                self.load_values(kind, cx);
                self.menu.search.read(cx).focus.clone()
            }
            Menu::Name => self.menu.name.read(cx).focus.clone(),
            Menu::Amount => self.statistics.amount.read(cx).focus.clone(),
            _ => self.menu.focus.clone(),
        };
        window.focus(&focus, cx);
        cx.notify();
    }

    pub fn open_menu_at(
        &mut self,
        menu: Menu,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.menu.at = Some(at);
        self.open_choice(menu, window, cx);
    }

    pub fn menu_at_point(
        &self,
        theme: Theme,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let (menu, at) = (self.menu.open?, self.menu.at?);
        Some(self.popup(menu, Some(at), theme, window, cx))
    }

    pub fn close_choice(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let was_open = self.menu.open.take().is_some();
        if was_open {
            window.focus(&self.books, cx);
            cx.notify();
        }
        was_open
    }

    /// What there is to choose, given all filters of other kinds.
    fn load_values(&mut self, kind: Kind, cx: &mut Context<Self>) {
        let mut visit = self.visit.clone();
        visit
            .filter
            .retain(|place| Kind::of(place).is_none_or(|(other, _)| other != kind));
        let query = self.search.read(cx).text().to_owned();
        let shelf = self.newest.clone();
        let covers = self.covers.clone().filter(|_| visit.is_catalogue());
        let find = async move {
            match covers {
                Some(covers) => covers.catalogue.values(kind, "", TEXTS.language),
                None => {
                    let found = visit.find(shelf, &query);
                    Ok(found.shelf.values(kind, &found.shown))
                }
            }
        };
        self.menu.loading = cx.spawn(async move |view, cx| {
            let values = cx.background_spawn(find).await;
            view.update(cx, |view, cx| {
                match values {
                    Ok(mut values) => {
                        let is_number =
                            [Kind::Decade, Kind::Rating, Kind::Length, Kind::Finished];
                        if is_number.contains(&kind) {
                            values.sort_by(|one, other| other.value.cmp(&one.value));
                        }
                        view.remember_names(&values);
                        view.menu.values = values;
                    }
                    Err(error) => view.fail(&error, cx),
                }
                cx.notify();
            })
            .ok();
        });
    }

    fn filter_kinds(&self) -> Vec<Kind> {
        let page = self.visit.page().map(|(kind, _)| kind);
        let kinds: &[Kind] = match self.visit.is_catalogue() {
            true if page == Some(Kind::Series) || self.visit.is_for_you() => &[],
            _ if self.visit.is_removed() => &[],
            true => &[Kind::Category, Kind::Tag, Kind::Language, Kind::Decade],
            false => &Kind::FILTERS,
        };
        // A book has one language and series, but can have several tags and authors.
        let is_useful = |kind: &&Kind| {
            let is_page = page == Some(**kind);
            !is_page || [Kind::Author, Kind::Category, Kind::Tag].contains(kind)
        };
        kinds.iter().filter(is_useful).copied().collect()
    }

    fn toggle_filter(&mut self, place: String, cx: &mut Context<Self>) {
        let kind = Kind::of(&place).map(|(kind, _)| kind);
        let is_catalogue = self.visit.is_catalogue();
        let filter = &mut self.visit.filter;
        if !filter.remove(&place) {
            // The catalogue can only look for one of these at a time.
            let is_single = [Some(Kind::Language), Some(Kind::Decade)].contains(&kind);
            if is_catalogue && is_single {
                filter.retain(|it| Kind::of(it).map(|(kind, _)| kind) != kind);
            }
            filter.insert(place);
        }
        self.filter_changed(cx);
    }

    pub fn clear_filter(&mut self, cx: &mut Context<Self>) {
        self.visit.filter = BTreeSet::new();
        self.filter_changed(cx);
    }

    fn filter_changed(&mut self, cx: &mut Context<Self>) {
        self.scroll_to_top();
        self.show_books(cx);
        cx.notify();
    }

    pub fn tool_row(&self, theme: Theme, window: &Window, cx: &Context<Self>) -> Div {
        let chips = self.visit.filter.iter().map(|place| {
            let (kind, value) = Kind::of(place).unwrap_or((Kind::Tag, place));
            let name = self.name_of(kind, value);
            let place = place.clone();
            theme
                .button(
                    SharedString::from(format!("without {place}")),
                    format!("{name}, {}", TEXTS.remove_filter),
                    true,
                )
                .h(px(28.0))
                .gap_1()
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.toggle_filter(place.clone(), cx);
                }))
                .child(name)
                .child(icon(icon!("x"), theme.muted).size(px(14.0)))
        });
        let has_filter = !self.visit.filter.is_empty();
        let clear = has_filter.then(|| {
            theme
                .button("clear filter", TEXTS.clear_filter, false)
                .h(px(28.0))
                .text_color(theme.muted)
                .on_click(cx.listener(|view, _, _, cx| view.clear_filter(cx)))
                .child(TEXTS.clear_filter)
        });
        let query = self.search.read(cx).text().trim();
        let is_saved = self
            .open_view()
            .is_some_and(|it| it.query == query && it.filter == self.visit.filter);
        let is_part = has_filter || !query.is_empty();
        let can_save = is_part && !is_saved && !self.visit.is_catalogue();
        let can_save = can_save && !self.visit.is_removed();
        let save = can_save.then(|| {
            theme
                .button("save as list", TEXTS.save_as_list, false)
                .h(px(28.0))
                .text_color(theme.accent)
                .on_click(cx.listener(|view, event: &ClickEvent, window, cx| {
                    let name = view.open_view().map(|it| it.name.clone());
                    view.menu.list = SharedString::default();
                    view.ask_for_name(&name.unwrap_or_default(), window, cx);
                    view.menu.at = Some(event.position());
                }))
                .child(TEXTS.save_as_list)
        });
        let is_index = self.visit.index().is_some();
        let filter = (!is_index && !self.filter_kinds().is_empty()).then(|| {
            let is_open = matches!(self.menu.open, Some(Menu::Kinds | Menu::Filter(_)));
            let button =
                text_menu("filter", TEXTS.filter, icon!("list-filter"), is_open, theme);
            self.with_menu(
                Menu::Kinds,
                is_open,
                button.ml(px(-10.0)),
                theme,
                window,
                cx,
            )
        });
        let has_sort =
            !is_index && !self.visit.has_own_order() && !self.visit.is_for_you();
        let sort = has_sort.then(|| {
            let is_open = self.menu.open == Some(Menu::Sort);
            let button =
                text_menu("sort", TEXTS.sort, icon!("arrow-up-down"), is_open, theme);
            self.with_menu(Menu::Sort, is_open, button, theme, window, cx)
        });
        let has_columns = !is_index && self.layout == Layout::Table;
        let columns = has_columns.then(|| {
            let is_open = self.menu.open == Some(Menu::Columns);
            let button =
                text_menu("columns", TEXTS.columns, icon!("columns-3"), is_open, theme);
            self.with_menu(Menu::Columns, is_open, button, theme, window, cx)
        });
        let chips = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .children(filter)
            .children(chips)
            .children(clear)
            .children(save);
        let layouts = (!is_index).then(|| self.layout_buttons(theme, cx));
        div()
            .px(px(GAP))
            .pb_3()
            .flex()
            .items_start()
            .gap_1()
            .child(chips)
            .children(sort)
            .children(columns)
            .children(layouts.into_iter().flatten())
    }

    fn with_menu(
        &self,
        menu: Menu,
        is_open: bool,
        button: Stateful<Div>,
        theme: Theme,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let open = is_open.then_some(self.menu.open).flatten();
        let popup = open.map(|menu| self.popup(menu, None, theme, window, cx));
        let button = button.on_click(cx.listener(move |view, _, window, cx| {
            view.open_choice(menu, window, cx);
        }));
        div().relative().flex_none().child(button).children(popup)
    }

    fn popup(
        &self,
        menu: Menu,
        at: Option<Point<Pixels>>,
        theme: Theme,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        // Clicks beside the menu only close it.
        let size = window.viewport_size();
        let behind = div().occlude().w(size.width).h(size.height).on_mouse_down(
            gpui::MouseButton::Left,
            cx.listener(|view, _, window, cx| {
                view.close_choice(window, cx);
            }),
        );
        let behind = anchored().position(point(px(0.0), px(0.0))).child(behind);
        let list = div()
            .id("choices")
            .role(Role::Menu)
            .track_focus(&self.menu.focus)
            .max_h(px(480.0))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .children(self.choices(menu, theme, cx));
        let back = matches!(menu, Menu::Filter(_)).then(|| {
            let Some(Menu::Filter(kind)) = self.menu.open else {
                return div();
            };
            let back = theme
                .icon_button("all kinds", TEXTS.back, icon!("arrow-left"), false)
                .on_click(cx.listener(|view, _, window, cx| {
                    view.open_choice(Menu::Kinds, window, cx);
                }));
            let name = TEXTS.kind(kind);
            let line = div().flex().items_center().gap_1().pb_1();
            line.child(back)
                .child(div().w(px(84.0)).truncate().child(name))
                .child(div().flex_1().min_w_0().child(self.menu.search.clone()))
        });
        let menu = div()
            .occlude()
            .w(px(MENU_WIDTH))
            .p_1()
            .rounded_lg()
            .bg(theme.page)
            .border_1()
            .border_color(theme.hairline())
            .shadow(shadow(8.0))
            .children(back)
            .child(list);
        let menu = anchored().snap_to_window_with_margin(px(8.0)).child(menu);
        let menu = match at {
            Some(at) => menu.position(at),
            None => menu,
        };
        div()
            .absolute()
            .top(px(38.0))
            .left_0()
            .child(deferred(behind).with_priority(1))
            .child(deferred(menu).with_priority(2))
    }

    fn choices(&self, menu: Menu, theme: Theme, cx: &Context<Self>) -> Vec<AnyElement> {
        match menu {
            Menu::Kinds => {
                let kinds = self.filter_kinds().into_iter();
                let choices = kinds.map(|kind| {
                    let name = TEXTS.kind(kind);
                    let is_used = self.visit.filter.iter().any(|place| {
                        Kind::of(place).is_some_and(|(other, _)| other == kind)
                    });
                    choice(kind.name(), name.into(), None, is_used, theme)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.open_choice(Menu::Filter(kind), window, cx);
                        }))
                        .into_any_element()
                });
                choices.collect()
            }
            Menu::Filter(_) => self.value_choices(theme, cx),
            Menu::Sort if self.visit.is_catalogue() => {
                let choices = TEXTS.catalogue_orders().map(|(sort, name)| {
                    let is_chosen = self.catalogue_sort == sort;
                    choice(sort, name.into(), None, is_chosen, theme)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.catalogue_sort = sort;
                            view.close_choice(window, cx);
                            view.filter_changed(cx);
                        }))
                        .into_any_element()
                });
                choices.into()
            }
            Menu::Sort => {
                let orders = Column::ALL.map(|column| Some((column.order()?, column)));
                let choices = orders.into_iter().flatten().map(|(order, column)| {
                    let is_chosen = self.sort.order == order;
                    choice(column.name(), column.name().into(), None, is_chosen, theme)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.close_choice(window, cx);
                            if view.sort.order != order {
                                view.sort_by(order, window, cx);
                            }
                        }))
                        .into_any_element()
                });
                let is_reversed = self.sort.is_reversed;
                let turned =
                    choice("turned", TEXTS.turned.into(), None, is_reversed, theme);
                let turned = turned.on_click(cx.listener(|view, _, window, cx| {
                    view.close_choice(window, cx);
                    view.sort_by(view.sort.order, window, cx);
                }));
                let name = TEXTS.grouped.into();
                let grouped = choice("grouped", name, None, self.is_grouped, theme);
                let grouped = grouped.on_click(cx.listener(|view, _, window, cx| {
                    view.close_choice(window, cx);
                    view.is_grouped ^= true;
                    view.filter_changed(cx);
                }));
                let line = div().my_1().h(px(1.0)).flex_none().bg(theme.hairline());
                choices
                    .chain([line.into_any_element()])
                    .chain([turned, grouped].map(IntoElement::into_any_element))
                    .collect()
            }
            Menu::Columns => {
                let columns = Column::ALL.into_iter().filter(|it| *it != Column::Title);
                let choices = columns.map(|column| {
                    let is_chosen = self.settings.saved.columns.contains(&column);
                    choice(column.name(), column.name().into(), None, is_chosen, theme)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.toggle_column(column, window, cx);
                        }))
                        .into_any_element()
                });
                choices.collect()
            }
            Menu::Books => self.book_actions(theme, cx),
            Menu::List => self.list_actions(theme, cx),
            Menu::Name => vec![self.menu.name.clone().into_any_element()],
            Menu::Goals => self.goal_choices(theme, cx),
            Menu::Amount => self.amount_field(theme),
        }
    }

    fn value_choices(&self, theme: Theme, cx: &Context<Self>) -> Vec<AnyElement> {
        let typed = self.menu.search.read(cx).text().trim().to_lowercase();
        let values = self.menu.values.iter().filter_map(|entry| {
            let name = label(entry.kind, &entry.label);
            let is_shown = name.to_lowercase().contains(&typed);
            is_shown.then(|| (entry.place(), name, entry.count))
        });
        let choices = values.take(SHOWN).map(|(place, name, count)| {
            let is_chosen = self.visit.filter.contains(&place);
            let count = (count > 0).then_some(count);
            choice(SharedString::from(&place), name, count, is_chosen, theme)
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.toggle_filter(place.clone(), cx);
                }))
                .into_any_element()
        });
        let choices: Vec<_> = choices.collect();
        if choices.is_empty() {
            let empty = div().p_2().text_color(theme.muted);
            return vec![empty.child(TEXTS.nothing_known).into_any_element()];
        }
        choices
    }

    /// Columns stay in the order of `Column::ALL`.
    fn toggle_column(
        &mut self,
        column: Column,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let chosen = &self.settings.saved.columns;
        let columns = Column::ALL.into_iter();
        let columns = columns.filter(|it| chosen.contains(it) != (*it == column));
        let columns = columns.collect();
        self.change_settings(
            |settings| settings.columns = columns,
            window,
            cx,
            |_, _, _| (),
        );
    }
}

fn text_menu(
    id: &'static str,
    name: &'static str,
    picture: &'static [u8],
    is_open: bool,
    theme: Theme,
) -> Stateful<Div> {
    theme
        .button(id, name, is_open)
        .aria_expanded(is_open)
        .text_color(theme.muted)
        .child(icon(picture, theme.muted).size(px(16.0)))
        .child(name)
}

pub fn choice(
    id: impl Into<gpui::ElementId>,
    name: SharedString,
    count: Option<usize>,
    is_chosen: bool,
    theme: Theme,
) -> Stateful<Div> {
    let mark = icon(icon!("check"), theme.accent).size(px(16.0));
    let mark = div()
        .w(px(16.0))
        .flex_none()
        .children(is_chosen.then_some(mark));
    theme
        .button(id, name.clone(), false)
        .role(Role::MenuItemCheckBox)
        .aria_selected(is_chosen)
        .h(px(32.0))
        .child(mark)
        .child(div().flex_1().min_w_0().truncate().child(name))
        .children(count.map(|count| {
            let count = div().text_xs().child(TEXTS.number(count));
            count.text_color(theme.muted)
        }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        folders::Folders,
        library_view::tests::{open, wait},
        settings::Settings,
    };
    use gpui::TestAppContext;

    #[gpui::test]
    fn chooses_filters_and_columns(cx: &mut TestAppContext) {
        let (folder, view, mut cx) = open(["Momo", "Emma"], cx);
        let cx = &mut cx;
        view.update_in(cx, |view, window, cx| {
            view.open_choice(Menu::Filter(Kind::Author), window, cx);
        });
        wait(&view, cx, |view| view.menu.values.len() == 1);
        cx.simulate_input("en");
        cx.simulate_keystrokes("tab space");
        wait(&view, cx, |view| view.visit.filter.contains("author:Ende"));
        cx.simulate_keystrokes("escape");
        assert!(view.read_with(cx, |view, _| view.menu.open.is_none()));

        view.update_in(cx, |view, window, cx| {
            view.toggle_column(Column::Added, window, cx);
            view.toggle_column(Column::Description, window, cx);
        });
        let file = Folders::inside(folder.path()).settings();
        let columns = [
            Column::Title,
            Column::Author,
            Column::Shelf,
            Column::Description,
        ];
        wait(&view, cx, |_| Settings::read(&file).columns == columns);
    }
}
