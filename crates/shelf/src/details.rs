// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use crate::{
    books::{Picture, cover},
    field::{Field, FieldEvent},
    library_view::LibraryView,
    texts::TEXTS,
    theme::{GAP, SERIF, Theme, icon, shadow},
};
use gpui::{
    Context, Div, Entity, Role, SharedString, Stateful, Subscription, Window, deferred,
    div, prelude::*, px,
};
use jiff::{Timestamp, civil::Date, tz::TimeZone};
use library::put_on;
use serde_json::{Map, Value, json};

pub const DETAILS_WIDTH: f32 = 320.0;
pub const LARGE_COVER_WIDTH: f32 = 160.0;

/// What is known about the chosen book.
pub struct Details {
    pub item: String,
    pub cover: Picture,
    pub is_menu_open: bool,
    /// In the catalogue, but not in the library.
    pub is_new: bool,
    /// What the catalogue knows, see `Catalogue::work`.
    pub work: Value,
    /// Shows the whole description and all editions.
    pub is_work_open: bool,
    fields: Map<String, Value>,
    /// The text fields by the name of what they change.
    inputs: [(&'static str, Entity<Field>); 4],
    list: Entity<Field>,
    _subscriptions: Vec<Subscription>,
}

impl Details {
    pub fn new(
        item: String,
        window: &mut Window,
        cx: &mut Context<LibraryView>,
    ) -> Details {
        let mut subscriptions = Vec::new();
        let mut field = |label, hint, role, cx: &mut Context<LibraryView>| {
            let field = cx.new(|cx| Field::new(label, hint, role, window, cx));
            let save = |view: &mut LibraryView,
                        _: &Entity<Field>,
                        event: &FieldEvent,
                        window: &mut Window,
                        cx: &mut Context<LibraryView>| {
                if matches!(event, FieldEvent::Done) {
                    view.save_details(window, cx);
                }
            };
            subscriptions.push(cx.subscribe_in(&field, window, save));
            field
        };
        let (line, lines) = (Role::TextInput, Role::MultilineTextInput);
        Details {
            item,
            cover: Picture::Loading,
            is_menu_open: false,
            is_new: false,
            work: Value::Null,
            is_work_open: false,
            fields: Map::new(),
            inputs: [
                ("started", field(TEXTS.started, TEXTS.add_date, line, cx)),
                ("finished", field(TEXTS.finished, TEXTS.add_date, line, cx)),
                ("notes", field(TEXTS.notes, TEXTS.add_notes, lines, cx)),
                ("review", field(TEXTS.review, TEXTS.review, lines, cx)),
            ],
            list: field(TEXTS.add_list, TEXTS.add_list, line, cx),
            _subscriptions: subscriptions,
        }
    }

    pub fn update(&mut self, fields: Map<String, Value>, cx: &mut Context<LibraryView>) {
        self.fields = fields;
        for (name, input) in &self.inputs {
            let value = self.fields.get(*name).unwrap_or(&Value::Null);
            let text = match value.as_i64() {
                Some(time) => date_text(time),
                None => value.as_str().unwrap_or_default().into(),
            };
            input.update(cx, |input, cx| input.update(&text, cx));
        }
    }

    /// What the user typed since the last time, and whether all of it was understood.
    pub fn take_typed(
        &self,
        cx: &mut Context<LibraryView>,
    ) -> (Map<String, Value>, bool) {
        let mut typed = Map::new();
        let mut is_understood = true;
        for (name, input) in &self.inputs {
            let Some(text) = input.read(cx).unsaved().map(str::to_owned) else {
                continue;
            };
            let is_date = ["started", "finished"].contains(name);
            let value = match text.trim() {
                "" => Some(Value::Null),
                text if is_date => parse_date(text).map(Value::from),
                _ => Some(text.into()),
            };
            is_understood &= value.is_some();
            input.update(cx, |input, cx| match value.is_some() {
                true => input.mark_saved(),
                false => input.revert(cx),
            });
            typed.extend(value.map(|value| ((*name).into(), value)));
        }

        let list = self.list.read(cx).text().trim().to_owned();
        if !list.is_empty() {
            typed.extend([library::list(&list)]);
            self.list.update(cx, |list, cx| list.clear(cx));
        }
        (typed, is_understood)
    }

    #[cfg(test)]
    pub fn focus_notes(&self, window: &mut Window, cx: &mut Context<LibraryView>) {
        let notes = &self.inputs[2].1;
        window.focus(&notes.read(cx).focus.clone(), cx);
    }

    pub fn text(&self, name: &str) -> &str {
        let value = self.fields.get(name).and_then(Value::as_str);
        value.unwrap_or_default()
    }

    /// For the first change of a new book.
    pub fn with_found(&self, set: Map<String, Value>) -> Map<String, Value> {
        let mut all = self.fields.clone();
        all.insert("added".into(), Timestamp::now().as_millisecond().into());
        all.insert("removed".into(), Value::Null);
        all.extend(set);
        all
    }

    fn put_on(&self, shelf: &str) -> Value {
        match self.text("shelf") == shelf {
            true => json!({ "shelf": null }),
            false => put_on(&self.fields, shelf),
        }
    }

    pub fn render(
        &self,
        window: &mut Window,
        cx: &mut Context<LibraryView>,
    ) -> Stateful<Div> {
        let theme = Theme::of(window, cx);
        let (title, author) = (self.text("title"), self.text("author"));
        let added = self.fields.get("added").and_then(Value::as_i64);
        let added = added.map(|time| {
            let date = div().px(px(10.0)).child(date_text(time));
            labelled(theme, TEXTS.added, date)
        });
        let title_line = div().pt_5().font_family(SERIF).text_xl();

        div()
            .id("details")
            .role(Role::Complementary)
            .aria_label(title.to_owned())
            .w(px(DETAILS_WIDTH))
            .h_full()
            .flex_none()
            .overflow_y_scroll()
            .bg(theme.side)
            .px(px(GAP))
            .py_5()
            .flex()
            .flex_col()
            .child(self.menu(theme, cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .text_center()
                    .pt_7()
                    .child(cover(theme, &self.cover, title, author, LARGE_COVER_WIDTH))
                    .child(title_line.line_height(px(26.0)).child(title.to_owned()))
                    .child(div().text_color(theme.muted).child(author.to_owned())),
            )
            .children(self.read_button(theme, cx))
            .child(self.shelves(theme, cx))
            .child(self.stars(theme, cx))
            .child(div().children(self.dates(theme)).children(added))
            .children(self.texts(theme, cx))
            .child(self.lists(theme, cx))
            .children(self.about(theme, cx))
    }

    /// Adds a new book. None for a book without a file.
    fn read_button(&self, theme: Theme, cx: &Context<LibraryView>) -> Option<Div> {
        if self.is_new {
            let add = theme.main_button("add", TEXTS.add_book);
            let add = add.on_click(cx.listener(|view, _, window, cx| {
                view.change(json!({}), window, cx);
            }));
            return Some(div().pt_5().flex().justify_center().child(add));
        }
        self.fields.get("file")?;
        let part = self.fields.get("position").and_then(|it| it.get("part"));
        let label = match part.and_then(Value::as_f64) {
            Some(part) => {
                let percent = (part * 100.0).round();
                format!("{} · {percent} %", TEXTS.continue_reading)
            }
            None => TEXTS.start_reading.into(),
        };
        let button = theme.main_button("read", label);
        let button = button.on_click(cx.listener(|view, _, window, cx| {
            view.read(window, cx);
        }));
        Some(div().pt_5().flex().justify_center().child(button))
    }

    fn menu(&self, theme: Theme, cx: &mut Context<LibraryView>) -> Div {
        let more = theme
            .icon_button("more", TEXTS.more, icon!("ellipsis"), self.is_menu_open)
            .aria_expanded(self.is_menu_open)
            .on_click(cx.listener(|view, _, _, cx| view.open_menu(true, cx)));
        let close = theme
            .icon_button("close", TEXTS.close, icon!("x"), false)
            .on_click(cx.listener(|view, _, window, cx| view.close_details(window, cx)));
        let menu = self.is_menu_open.then(|| {
            let remove = theme
                .button("remove", TEXTS.remove, false)
                .role(Role::MenuItem)
                .aria_keyshortcuts("Delete")
                .on_click(cx.listener(|view, _, window, cx| view.remove(window, cx)))
                .child(TEXTS.remove);
            div()
                .absolute()
                .top(px(40.0))
                .right_0()
                .w(px(160.0))
                .p_1()
                .occlude()
                .rounded_lg()
                .bg(theme.page)
                .border_1()
                .border_color(theme.hairline())
                .shadow(shadow(8.0))
                .on_mouse_down_out(
                    cx.listener(|view, _, _, cx| view.open_menu(false, cx)),
                )
                .child(remove)
        });
        div()
            .relative()
            .mr(px(-8.0))
            .flex()
            .justify_end()
            .when(!self.is_new, |it| it.child(more))
            .children(menu.map(deferred))
            .child(close)
    }

    /// Icons in one row, of which the chosen one has its name beside it.
    fn shelves(&self, theme: Theme, cx: &mut Context<LibraryView>) -> Stateful<Div> {
        let buttons = TEXTS.shelves().map(|(shelf, name, picture)| {
            let is_chosen = self.text("shelf") == shelf;
            let change = self.put_on(shelf);
            theme
                .icon_button(shelf, name, picture, is_chosen)
                .role(Role::RadioButton)
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.change(change.clone(), window, cx);
                }))
                .when(is_chosen, |button| button.child(name))
        });
        div()
            .id("shelves")
            .role(Role::RadioGroup)
            .aria_label(TEXTS.shelf)
            .pt_4()
            .flex()
            .justify_center()
            .gap_1()
            .children(buttons)
    }

    fn stars(&self, theme: Theme, cx: &mut Context<LibraryView>) -> Stateful<Div> {
        let rating = self.fields.get("rating").and_then(Value::as_i64);
        let stars = (1..=5).map(|star| {
            let is_same = rating == Some(star);
            let change = json!({ "rating": (!is_same).then_some(star) });
            let (picture, color) = match rating >= Some(star) {
                true => (icon!("star-filled"), theme.accent),
                false => (icon!("star"), theme.muted),
            };
            theme
                .button(("star", star as usize), format!("{star}/5"), false)
                .role(Role::RadioButton)
                .aria_selected(is_same)
                .px_1()
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.change(change.clone(), window, cx);
                }))
                .child(icon(picture, color))
        });
        div()
            .id("rating")
            .role(Role::RadioGroup)
            .aria_label(TEXTS.rating)
            .pt_1()
            .pb_4()
            .flex()
            .justify_center()
            .children(stars)
    }

    /// Only those that a book on this shelf can have.
    fn dates(&self, theme: Theme) -> impl Iterator<Item = Div> {
        let shelf = self.text("shelf");
        let [started, finished, ..] = &self.inputs;
        let has_started = !["", "Want"].contains(&shelf);
        let has_finished = shelf == "Read";
        let dates = [(started, has_started), (finished, has_finished)];
        let dates = dates.into_iter().filter(|(_, is_shown)| *is_shown);
        dates
            .zip([TEXTS.started, TEXTS.finished])
            .map(move |(((_, input), _), label)| labelled(theme, label, input.clone()))
    }

    fn texts(
        &self,
        theme: Theme,
        cx: &Context<LibraryView>,
    ) -> impl Iterator<Item = Div> {
        let [.., notes, review] = &self.inputs;
        let review = (!self.text("review").is_empty()).then_some(review);
        [Some(notes), review]
            .into_iter()
            .flatten()
            .map(move |(_, input)| {
                let field = input.read(cx);
                let label = (!field.text().is_empty()).then(|| field.label());
                let label = label.map(|it| {
                    let label = div().pt_3().text_xs();
                    label.text_color(theme.muted).child(it)
                });
                div().children(label).child(quiet(input.clone()))
            })
    }

    fn lists(&self, theme: Theme, cx: &mut Context<LibraryView>) -> Div {
        let lists = self.fields.iter().filter_map(|(field, name)| {
            field.starts_with("list:").then_some(())?;
            Some((field.clone(), name.as_str()?.to_owned()))
        });
        let buttons: Vec<_> = lists
            .map(|(field, name)| {
                let label = format!("{name}, {}", TEXTS.leave_list);
                let id = SharedString::from(field.clone());
                let change = json!({ field: null });
                theme
                    .button(id, label, true)
                    .h(px(28.0))
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.change(change.clone(), window, cx);
                    }))
                    .child(name)
                    .child(icon(icon!("x"), theme.muted).size(px(14.0)))
            })
            .collect();
        let has_lists = !buttons.is_empty();
        let buttons = div().flex().flex_wrap().gap_1().children(buttons);
        div()
            .when(has_lists, |it| it.child(buttons.pt_3().pb_1()))
            .child(quiet(self.list.clone()))
    }
}

/// A field whose text is in line with all else.
fn quiet(input: Entity<Field>) -> Div {
    div().mx(px(-10.0)).child(input)
}

pub fn labelled(theme: Theme, label: &'static str, value: impl IntoElement) -> Div {
    let label = div()
        .w(px(104.0))
        .flex_none()
        .text_color(theme.muted)
        .child(label);
    let value = div().flex_1().min_w_0().child(value);
    div()
        .min_h(px(36.0))
        .flex()
        .items_center()
        .child(label)
        .child(value)
}

/// The day in the language of the system.
pub fn date_text(time: i64) -> String {
    let Ok(time) = Timestamp::from_millisecond(time) else {
        return String::new();
    };
    time.to_zoned_datetime(TimeZone::system())
        .strftime(TEXTS.date_format)
        .to_string()
}

/// The day and the time.
pub fn time_text(time: i64) -> String {
    let day = date_text(time);
    let time = Timestamp::from_millisecond(time).unwrap_or_default();
    let time = time.to_zoned_datetime(TimeZone::system());
    format!("{day}, {}", time.strftime("%H:%M"))
}

fn parse_date(text: &str) -> Option<i64> {
    let date = Date::strptime(TEXTS.date_format, text).or_else(|_| text.parse());
    let date: Date = date.ok()?;
    let start = date.to_zoned_datetime(TimeZone::system()).ok()?;
    Some(start.timestamp().as_millisecond())
}
