// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use crate::{
    books::{Picture, cover},
    field::{Field, FieldEvent},
    filters::Menu,
    library_view::LibraryView,
    settings::text_button,
    texts::TEXTS,
    theme::{GAP, SERIF, Theme, icon},
};
use gpui::{
    ClickEvent, Context, Div, Entity, FocusHandle, Role, SharedString, Stateful,
    Subscription, Window, div, prelude::*, px,
};
use jiff::{Timestamp, civil::Date, tz::TimeZone};
use library::{Book, Kind, Tag};
use serde_json::{Map, Value, json};

/// On the page of the book.
pub const LARGE_COVER_WIDTH: f32 = 220.0;
const COVER_WIDTH: f32 = 160.0;
const LEFT_COLUMN: f32 = 260.0;
const TEXT_WIDTH: f32 = 720.0;
pub const LABEL_WIDTH: f32 = 104.0;
/// Below this the page of a book has one column.
const TWO_COLUMNS: f32 = 640.0;
/// So many are shown at the side.
const FEW_TAGS: usize = 10;
/// What can be corrected about a book.
const EDITED: [&str; 8] = [
    "title", "author", "series", "volume", "language", "year", "pages", "isbn",
];

/// What links to pages, see `LibraryView::facts`.
#[derive(Default)]
pub struct Facts {
    pub series: String,
    pub volume: i64,
    /// Both are 0 if they are not known.
    pub year: i64,
    pub pages: i64,
    pub series_id: Option<u32>,
    pub tags: Vec<Tag>,
    pub author_ids: Vec<(String, Option<u32>)>,
    pub language: String,
    /// Why it is suggested.
    pub reason: Option<SharedString>,
}

/// What is known about the chosen book.
pub struct Details {
    pub item: String,
    pub cover: Picture,
    /// Whether what is known about it can be corrected now.
    pub is_edited: bool,
    /// In the catalogue, but not in the library.
    pub is_new: bool,
    /// In neither, until it is brought back.
    pub is_removed: bool,
    /// See `Book::twin`.
    has_twin: bool,
    /// Of books that became this one, see `Library::other_files`.
    pub other_files: Vec<(String, String)>,
    /// What the catalogue knows, see `Catalogue::work`.
    pub work: Value,
    /// Shows the whole description and all editions.
    pub is_work_open: bool,
    fields: Map<String, Value>,
    /// The text fields by the name of what they change.
    inputs: Vec<(&'static str, Entity<Field>)>,
    list: Entity<Field>,
    tag: Entity<Field>,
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
            is_edited: false,
            is_new: false,
            is_removed: false,
            has_twin: false,
            other_files: Vec::new(),
            work: Value::Null,
            is_work_open: false,
            fields: Map::new(),
            inputs: vec![
                ("title", field(TEXTS.title, TEXTS.title, line, cx)),
                ("author", field(TEXTS.author, TEXTS.author, line, cx)),
                (
                    "language",
                    field(TEXTS.language_heading, TEXTS.add, line, cx),
                ),
                ("year", field(TEXTS.year, TEXTS.add, line, cx)),
                ("pages", field(TEXTS.pages, TEXTS.add, line, cx)),
                ("isbn", field("ISBN", TEXTS.add, line, cx)),
                ("started", field(TEXTS.started, TEXTS.add_date, line, cx)),
                ("finished", field(TEXTS.finished, TEXTS.add_date, line, cx)),
                ("series", field(TEXTS.series, TEXTS.add_series, line, cx)),
                ("volume", field(TEXTS.volume, TEXTS.add_volume, line, cx)),
                ("lentTo", field(TEXTS.lent_to, TEXTS.lend, line, cx)),
                ("lentOn", field(TEXTS.lent_on, TEXTS.add_date, line, cx)),
                ("notes", field(TEXTS.notes, TEXTS.add_notes, lines, cx)),
                ("review", field(TEXTS.review, TEXTS.review, lines, cx)),
            ],
            list: field(TEXTS.add_list, TEXTS.add_list, line, cx),
            tag: field(TEXTS.add_tag, TEXTS.add_tag, line, cx),
            _subscriptions: subscriptions,
        }
    }

    /// `book` also has what only the catalogue knows.
    pub fn update(
        &mut self,
        fields: Map<String, Value>,
        book: Option<&Book>,
        cx: &mut Context<LibraryView>,
    ) {
        self.fields = fields;
        self.has_twin = book.is_some_and(|book| book.twin > 0);
        for (name, input) in &self.inputs {
            let value = self.fields.get(*name).unwrap_or(&Value::Null);
            let number = |number: i64| match number > 0 {
                true => number.to_string(),
                false => String::new(),
            };
            let text = match (*name, book) {
                ("series", Some(book)) => book.series.clone(),
                ("volume", Some(book)) => number(book.volume),
                ("year", Some(book)) => number(book.year),
                ("pages", Some(book)) => number(book.pages),
                ("started" | "finished" | "lentOn", _) => {
                    value.as_i64().map(date_text).unwrap_or_default()
                }
                ("language", _) => TEXTS
                    .language_name(value.as_str().unwrap_or_default())
                    .into(),
                _ => value.as_str().unwrap_or_default().into(),
            };
            input.update(cx, |input, cx| input.update(&text, cx));
        }
    }

    /// What the user typed since the last time, and what is wrong with the rest of it.
    pub fn take_typed(
        &self,
        cx: &mut Context<LibraryView>,
    ) -> (Map<String, Value>, Option<String>) {
        let mut typed = Map::new();
        let mut problem = None;
        for (name, input) in &self.inputs {
            let Some(text) = input.read(cx).unsaved().map(str::to_owned) else {
                continue;
            };
            let value = parse(name, &text);
            input.update(cx, |input, cx| match value.is_ok() {
                true => input.mark_saved(),
                false => input.revert(cx),
            });
            match value {
                Ok(value) => _ = typed.insert((*name).into(), value),
                Err(text) => problem = Some(text),
            }
        }
        // Since when is only known at this moment.
        match typed.get("lentTo") {
            Some(Value::Null) => _ = typed.insert("lentOn".into(), Value::Null),
            Some(_) if !self.fields.contains_key("lentOn") => {
                let now = Timestamp::now().as_millisecond();
                typed.entry("lentOn").or_insert(now.into());
            }
            _ => {}
        }
        let named = [
            (&self.list, library::list as fn(&str) -> _),
            (&self.tag, library::tag),
        ];
        for (input, field) in named {
            typed.extend(take_name(input, field, cx));
        }
        (typed, problem)
    }

    #[cfg(test)]
    pub fn focus_notes(&self, window: &mut Window, cx: &mut Context<LibraryView>) {
        let notes = self.input("notes");
        window.focus(&notes.read(cx).focus.clone(), cx);
    }

    pub fn input(&self, name: &str) -> &Entity<Field> {
        let input = self.inputs.iter().find(|(input, _)| *input == name);
        &input.expect("all are made at the start").1
    }

    pub fn fields(&self) -> &Map<String, Value> {
        &self.fields
    }

    pub fn text(&self, name: &str) -> &str {
        let value = self.fields.get(name).and_then(Value::as_str);
        value.unwrap_or_default()
    }

    pub fn rating(&self) -> Option<i64> {
        self.fields.get("rating").and_then(Value::as_i64)
    }

    /// Whether the user took this tag away.
    pub fn has_hidden(&self, tag: &str) -> bool {
        self.fields.get(tag).is_some_and(|label| label == "")
    }

    pub fn render(
        &self,
        facts: &Facts,
        width: f32,
        window: &mut Window,
        cx: &mut Context<LibraryView>,
    ) -> Stateful<Div> {
        let theme = Theme::of(window, cx);
        let (title, author) = (self.text("title"), self.text("author"));
        let title_line = div().pt_5().font_family(SERIF).text_xl();
        let title_line = title_line.line_height(px(26.0)).child(title.to_owned());
        let authors = self.authors(facts, theme, cx).justify_center();
        let is_edited = self.is_edited;
        div()
            .id("details")
            .role(Role::Complementary)
            .aria_label(title.to_owned())
            .w(px(width))
            .h_full()
            .flex_none()
            .overflow_y_scroll()
            .bg(theme.side)
            .px(px(GAP))
            .py_5()
            .flex()
            .flex_col()
            .child(self.menu(theme, false, cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .text_center()
                    .pt_7()
                    .child(cover(theme, &self.cover, title, author, COVER_WIDTH))
                    .when(!is_edited, |it| it.child(title_line).child(authors)),
            )
            .children(is_edited.then(|| self.edited(theme, cx).pt_5()))
            .children(self.read_button(facts, theme, cx))
            .child(shelf_buttons(self.text("shelf"), theme, cx))
            .child(star_buttons(self.rating(), theme, cx).pb_4())
            .children(self.twin(theme, cx))
            .children((!is_edited).then(|| self.links(facts, theme, cx)))
            .children(self.dates(theme))
            .children(self.added(theme))
            .children(self.other_files(theme, cx))
            .children(self.lent(theme, cx))
            .children(self.tags(facts, FEW_TAGS, theme, cx))
            .children(self.texts(theme, cx))
            .child(self.lists(theme, cx))
            .children(self.about(theme, cx))
    }

    /// All of it with more room, instead of the books.
    pub fn page(
        &self,
        facts: &Facts,
        focus: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<LibraryView>,
    ) -> Stateful<Div> {
        let theme = Theme::of(window, cx);
        let (title, author) = (self.text("title"), self.text("author"));
        let left = div()
            .w(px(LEFT_COLUMN))
            .flex_none()
            .flex()
            .flex_col()
            .items_center()
            .child(cover(theme, &self.cover, title, author, LARGE_COVER_WIDTH))
            .children(self.read_button(facts, theme, cx))
            .child(shelf_buttons(self.text("shelf"), theme, cx))
            .child(star_buttons(self.rating(), theme, cx).pb_4())
            .children(self.twin(theme, cx))
            .child(
                div()
                    .w_full()
                    .children(self.dates(theme))
                    .children(self.added(theme))
                    .children(self.other_files(theme, cx))
                    .children(self.lent(theme, cx))
                    .child(self.lists(theme, cx)),
            );
        let title_line = div().font_family(SERIF).text_size(px(32.0));
        let head = match self.is_edited {
            true => self.edited(theme, cx),
            false => div()
                .child(title_line.line_height(px(40.0)).child(title.to_owned()))
                .child(self.authors(facts, theme, cx).ml(px(-10.0)))
                .child(self.links(facts, theme, cx).pt_3()),
        };
        let right = div()
            .flex_1()
            .min_w_0()
            .max_w(px(TEXT_WIDTH))
            .flex()
            .flex_col()
            .child(head)
            .children(self.tags(facts, usize::MAX, theme, cx))
            .children(self.texts(theme, cx))
            .children(self.about(theme, cx));
        let is_narrow = f32::from(window.viewport_size().width) < TWO_COLUMNS + 320.0;
        let columns = div()
            .flex()
            .gap(px(2.0 * GAP))
            .when(is_narrow, |it| it.flex_col())
            .child(left)
            .child(right);
        div()
            .track_focus(focus)
            .id("page of the book")
            .role(Role::Main)
            .aria_label(title.to_owned())
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(2.0 * GAP))
            .pt_4()
            .pb(px(2.0 * GAP))
            .child(columns)
    }

    fn added(&self, theme: Theme) -> Option<Div> {
        let time = self.fields.get("added").and_then(Value::as_i64)?;
        let date = div().px(px(10.0)).child(date_text(time));
        Some(labelled(theme, TEXTS.added, date))
    }

    fn twin(&self, theme: Theme, cx: &Context<LibraryView>) -> Option<Div> {
        let compare = text_button(theme, "compare", TEXTS.compare);
        let compare =
            compare.on_click(cx.listener(|view, _, window, cx| view.compare(window, cx)));
        let line = div().pb_2().flex().items_center().justify_center();
        let line = line.child(div().text_color(theme.muted).child(TEXTS.twice));
        self.has_twin.then(|| line.child(compare))
    }

    /// Who has it and since when.
    fn lent(&self, theme: Theme, cx: &Context<LibraryView>) -> Option<Div> {
        if self.is_new {
            return None;
        }
        let borrower = self.input("lentTo").clone();
        if self.text("lentTo").is_empty() {
            return Some(quiet(borrower));
        }
        let back = text_button(theme, "given back", TEXTS.given_back);
        let back =
            back.on_click(cx.listener(|view, _, window, cx| view.give_back(window, cx)));
        let since = self.input("lentOn").clone();
        Some(
            div()
                .child(labelled(theme, TEXTS.lent_to, borrower))
                .child(labelled(theme, TEXTS.lent_on, since))
                .child(div().pl(px(LABEL_WIDTH)).flex().child(back)),
        )
    }

    /// Those that books had which became this one. One click reads another.
    fn other_files(&self, theme: Theme, cx: &Context<LibraryView>) -> Option<Div> {
        if self.is_new || self.other_files.is_empty() {
            return None;
        }
        let files = self.other_files.iter().enumerate();
        let files = files.map(|(number, (item, kind))| {
            let name = match kind.is_empty() {
                true => TEXTS.file.into(),
                false => kind.to_uppercase(),
            };
            let (book, item) = (self.item.clone(), item.clone());
            theme
                .button(
                    ("file", number),
                    format!("{}: {name}", TEXTS.use_file),
                    false,
                )
                .text_color(theme.accent)
                .on_click(cx.listener(move |view, _, window, cx| {
                    let (book, item) = (book.clone(), item.clone());
                    view.edit(window, cx, move |library| {
                        library.swap_files(&book, &item)
                    });
                }))
                .child(name)
        });
        let files = div().flex().flex_wrap().children(files);
        Some(labelled(theme, TEXTS.use_file, files))
    }

    fn authors(&self, facts: &Facts, theme: Theme, cx: &Context<LibraryView>) -> Div {
        let names = self.text("author").split(", ").filter(|it| !it.is_empty());
        let links = names.map(|name| {
            let known = facts.author_ids.iter().find(|(known, _)| known == name);
            let id = known.and_then(|(_, id)| *id);
            LibraryView::page_link(theme, Kind::Author, name, name, id, cx)
                .text_color(theme.muted)
        });
        div().flex().flex_wrap().max_w_full().children(links)
    }

    /// The fields to correct what is known, with a button to be done.
    fn edited(&self, theme: Theme, cx: &Context<LibraryView>) -> Div {
        let fields = EDITED.map(|name| {
            let input = self.input(name);
            let field = div().rounded_md().bg(theme.field).child(input.clone());
            labelled(theme, input.read(cx).label(), field.my(px(2.0)))
        });
        let done = theme.main_button("done", TEXTS.done);
        let done = done.on_click(cx.listener(|view, _, window, cx| {
            view.edit_details(false, window, cx);
        }));
        div()
            .children(fields)
            .child(div().pt_3().pl(px(LABEL_WIDTH)).flex().child(done))
    }

    /// The series, the language, the year and the number of pages.
    fn links(&self, facts: &Facts, theme: Theme, cx: &Context<LibraryView>) -> Div {
        let Facts { series, volume, .. } = facts;
        let has_series = !series.is_empty();
        let series = has_series.then(|| {
            let name = match *volume > 0 {
                true => format!("{series} · {} {volume}", TEXTS.volume),
                false => series.clone(),
            };
            let id = facts.series_id;
            let link = LibraryView::page_link(theme, Kind::Series, series, &name, id, cx);
            labelled(theme, TEXTS.series, div().flex().child(link))
        });
        let language = facts.language.split(['-', '_']).next().unwrap_or_default();
        let has_language = !language.is_empty();
        let language = has_language.then(|| {
            let link = LibraryView::page_link(
                theme,
                Kind::Language,
                language,
                language,
                None,
                cx,
            );
            labelled(theme, TEXTS.language_heading, div().flex().child(link))
        });
        let numbers = [
            (TEXTS.first_published, facts.year),
            (TEXTS.pages, facts.pages),
        ];
        let numbers = numbers.into_iter().filter(|(_, number)| *number > 0);
        let numbers = numbers.map(|(label, number)| {
            labelled(theme, label, div().px(px(10.0)).child(number.to_string()))
        });
        div().children(series).children(language).children(numbers)
    }

    /// Categories and tags. Those of a book in the library can be changed.
    fn tags(
        &self,
        facts: &Facts,
        limit: usize,
        theme: Theme,
        cx: &Context<LibraryView>,
    ) -> Option<Div> {
        if self.is_new && facts.tags.is_empty() {
            return None;
        }
        // What kind of book it is says more than what occurs in it.
        let mut tags: Vec<_> = facts.tags.iter().collect();
        tags.sort_by_key(|tag| !tag.is_category());
        let chips = tags.into_iter().take(limit).map(|tag| {
            let kind = match tag.is_category() {
                true => Kind::Category,
                false => Kind::Tag,
            };
            let link =
                LibraryView::page_link(theme, kind, &tag.slug, &tag.label, None, cx);
            let field = format!("tag:{}", tag.slug);
            // Only an own tag can go without a trace.
            let is_own = tag.category.is_empty();
            let change = json!({ field: (!is_own).then_some("") });
            let label = format!("{}: {}", TEXTS.remove_tag, tag.label);
            let remove = theme
                .button(SharedString::from(format!("no {}", tag.slug)), label, false)
                .h(px(28.0))
                .px_0()
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.change(change.clone(), window, cx);
                }))
                .child(icon(icon!("x"), theme.muted).size(px(14.0)));
            let chip = div().flex().max_w_full().rounded_md().bg(theme.field);
            chip.child(link)
                .when(!self.is_new, |chip| chip.child(remove))
        });
        let chips = div().pt_3().flex().flex_wrap().gap_1().children(chips);
        let add = (!self.is_new).then(|| quiet(self.tag.clone()));
        Some(div().child(chips).children(add))
    }

    /// Adds a new book. None for a book without a file.
    fn read_button(
        &self,
        facts: &Facts,
        theme: Theme,
        cx: &Context<LibraryView>,
    ) -> Option<Div> {
        if self.is_new {
            let label = match self.is_removed {
                true => TEXTS.bring_back,
                false => TEXTS.add_book,
            };
            let add = theme.main_button("add", label);
            let add = add.on_click(cx.listener(|view, _, window, cx| {
                view.change(json!({}), window, cx);
            }));
            let add = div().pt_5().flex().justify_center().gap_1().child(add);
            let Some(reason) = facts.reason.clone() else {
                return Some(add);
            };
            let dismiss = theme
                .icon_button("dismiss", TEXTS.dismiss, icon!("thumbs-down"), false)
                .on_click(cx.listener(|view, _, window, cx| view.dismiss(window, cx)));
            let reason = div().pt_3().text_center().child(reason);
            return Some(div().child(reason).child(add.child(dismiss)));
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

    pub fn menu(
        &self,
        theme: Theme,
        is_page: bool,
        cx: &mut Context<LibraryView>,
    ) -> Div {
        let (label, picture) = match is_page {
            true => (TEXTS.close_page, icon!("minimize-2")),
            false => (TEXTS.open_page, icon!("maximize-2")),
        };
        let size =
            theme
                .icon_button("page", label, picture, false)
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.open_book_page(!is_page, window, cx);
                }));
        let is_edited = self.is_edited;
        let edit = theme
            .icon_button("edit", TEXTS.edit, icon!("pencil-line"), is_edited)
            .aria_expanded(is_edited)
            .on_click(cx.listener(move |view, _, window, cx| {
                view.edit_details(!is_edited, window, cx);
            }));
        let more = theme
            .icon_button("more", TEXTS.more, icon!("ellipsis"), false)
            .on_click(cx.listener(|view, event: &ClickEvent, window, cx| {
                view.open_menu_at(Menu::Books, event.position(), window, cx);
            }));
        let close = theme
            .icon_button("close", TEXTS.close, icon!("x"), false)
            .on_click(cx.listener(|view, _, window, cx| view.close_details(window, cx)));
        div()
            .mr(px(-8.0))
            .flex()
            .justify_end()
            .when(!self.is_new, |it| it.child(edit))
            .child(more)
            .child(size)
            .child(close)
    }

    /// Only those that a book on this shelf can have.
    fn dates(&self, theme: Theme) -> impl Iterator<Item = Div> {
        let shelf = self.text("shelf");
        let has_started = !["", "Want"].contains(&shelf);
        let has_finished = shelf == "Read";
        let dates = [
            ("started", TEXTS.started, has_started),
            ("finished", TEXTS.finished, has_finished),
        ];
        let dates = dates.into_iter().filter(|(.., is_shown)| *is_shown);
        dates
            .map(move |(name, label, _)| labelled(theme, label, self.input(name).clone()))
    }

    fn texts(
        &self,
        theme: Theme,
        cx: &Context<LibraryView>,
    ) -> impl Iterator<Item = Div> {
        let has_review = !self.text("review").is_empty();
        [Some("notes"), has_review.then_some("review")]
            .into_iter()
            .flatten()
            .map(move |name| {
                let input = self.input(name);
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

/// Icons in one row, of which the chosen one has its name beside it.
pub fn shelf_buttons(
    chosen: &str,
    theme: Theme,
    cx: &Context<LibraryView>,
) -> Stateful<Div> {
    let buttons = TEXTS.shelves().map(|(shelf, name, picture)| {
        let is_chosen = chosen == shelf;
        theme
            .icon_button(shelf, name, picture, is_chosen)
            .role(Role::RadioButton)
            .on_click(cx.listener(move |view, _, window, cx| {
                view.put_on(shelf, is_chosen, window, cx);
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

pub fn star_buttons(
    rating: Option<i64>,
    theme: Theme,
    cx: &Context<LibraryView>,
) -> Stateful<Div> {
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
        .flex()
        .justify_center()
        .children(stars)
}

/// A field whose text is in line with all else.
pub fn quiet(input: Entity<Field>) -> Div {
    div().mx(px(-10.0)).child(input)
}

pub fn labelled(theme: Theme, label: &'static str, value: impl IntoElement) -> Div {
    let label = div()
        .w(px(LABEL_WIDTH))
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

/// The value of a field that the user typed, or what is wrong with it.
pub fn parse(name: &str, text: &str) -> Result<Value, String> {
    let like = |text: &str, example: String| format!("{text}: {example}");
    match (name, text.trim()) {
        ("title", "") => Err(TEXTS.no_title.into()),
        // Takes away the series of the catalogue.
        ("series", "") => Ok("".into()),
        (_, "") => Ok(Value::Null),
        ("notes" | "review", _) => Ok(text.into()),
        ("started" | "finished" | "lentOn", text) => {
            let now = Timestamp::now().as_millisecond();
            let date = parse_date(text).map(Value::from);
            date.ok_or_else(|| like(TEXTS.wrong_date, date_text(now)))
        }
        ("volume" | "year" | "pages", text) => {
            let number = text.parse::<u32>().map(Value::from);
            number.map_err(|_| TEXTS.wrong_number.into())
        }
        ("language", text) => {
            let example = TEXTS.language_name(TEXTS.language).into();
            let code = TEXTS.language_code(text).map(Value::from);
            code.ok_or_else(|| like(TEXTS.wrong_language, example))
        }
        (_, text) => Ok(text.into()),
    }
}

/// What was typed into the field for a list or tag, which is empty again afterwards.
pub fn take_name(
    input: &Entity<Field>,
    field: fn(&str) -> (String, Value),
    cx: &mut Context<LibraryView>,
) -> Option<(String, Value)> {
    let name = input.read(cx).text().trim().to_owned();
    if name.is_empty() {
        return None;
    }
    input.update(cx, |input, cx| input.clear(cx));
    Some(field(&name))
}

fn parse_date(text: &str) -> Option<i64> {
    let date = Date::strptime(TEXTS.date_format, text).or_else(|_| text.parse());
    let date: Date = date.ok()?;
    let start = date.to_zoned_datetime(TimeZone::system()).ok()?;
    Some(start.timestamp().as_millisecond())
}
