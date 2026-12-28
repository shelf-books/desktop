// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

//! The page with what was read, the goals and the year in review. Every figure leads to
//! its books.

use crate::{
    field::{Field, FieldEvent},
    filters::{Menu, choice},
    library_view::{LibraryView, Message},
    places::{Visit, bar, label, picture},
    review,
    settings::{Settings, note, section, text_button},
    texts::TEXTS,
    theme::{GAP, SERIF, Theme, Tooltip},
};
use anyhow::Result;
use gpui::{
    AnyElement, ClickEvent, Context, Div, Entity, FocusHandle, KeyDownEvent, RenderImage,
    Role, ScrollHandle, SharedString, Stateful, Task, Window, div, img, prelude::*, px,
    transparent_black,
};
use jiff::ZonedDateTime;
use library::{Day, Entry, Goal, Kind, PAGES_A_DAY, Part, Statistics};
use std::sync::Arc;

pub const STATISTICS: &str = "statistics";
const ROWS: usize = 5;
/// Of the page, from which two sections are side by side.
const TWO_COLUMNS: f32 = 720.0;
const CHART_HEIGHT: f32 = 96.0;
const LARGEST_DAY: f32 = 16.0;
const DAY_GAP: f32 = 3.0;
const WEEKS: f32 = 54.0;
const VALUES: usize = 6;
const REVIEW_WIDTH: f32 = 400.0;

pub struct StatisticsPage {
    found: Option<Arc<Statistics>>,
    review: Option<Arc<RenderImage>>,
    /// The chosen one of the calendar.
    day: Option<usize>,
    calendar: FocusHandle,
    rows: [FocusHandle; ROWS],
    scroll: ScrollHandle,
    /// Of the goal for `Menus::list`.
    pub amount: Entity<Field>,
}

impl StatisticsPage {
    pub fn new(window: &mut Window, cx: &mut Context<LibraryView>) -> StatisticsPage {
        let (name, role) = (TEXTS.amount, Role::TextInput);
        let amount = cx.new(|cx| Field::new(name, name, role, window, cx));
        let typed = |view: &mut LibraryView,
                     _: &Entity<Field>,
                     event: &FieldEvent,
                     window: &mut Window,
                     cx: &mut Context<LibraryView>| {
            let is_open = view.menu.open == Some(Menu::Amount);
            if is_open && matches!(event, FieldEvent::Done) {
                view.amount_given(window, cx);
            }
        };
        cx.subscribe_in(&amount, window, typed).detach();
        StatisticsPage {
            found: None,
            review: None,
            day: None,
            calendar: cx.focus_handle().tab_stop(true),
            rows: [(); ROWS].map(|()| cx.focus_handle()),
            scroll: ScrollHandle::new(),
            amount,
        }
    }
}

/// The large numbers with their names.
pub fn figures(statistics: &Statistics) -> [(String, &'static str); 3] {
    let count = |number: usize, name| (TEXTS.number(number), name);
    [
        count(statistics.books.len(), TEXTS.books),
        count(statistics.pages as usize, TEXTS.pages_read),
        count(statistics.reading_days, TEXTS.reading_days),
    ]
}

impl Visit {
    /// None is for all years.
    fn statistics(year: Option<i16>) -> Visit {
        let mut visit = Visit::to(STATISTICS);
        let year = year.map(|year| Kind::Finished.place(&format!("{year:04}")));
        visit.filter = year.into_iter().collect();
        visit
    }

    pub fn is_statistics(&self) -> bool {
        self.place == STATISTICS
    }

    fn year(&self) -> Option<i16> {
        Kind::of(self.filter.first()?)?.1.parse().ok()
    }
}

impl LibraryView {
    pub fn open_statistics(&mut self, cx: &mut Context<Self>) {
        self.go(Visit::statistics(Some(ZonedDateTime::now().year())), cx);
    }

    /// What is typed is looked for in all books.
    pub fn leave_statistics(&mut self, cx: &mut Context<Self>) {
        let query = self.search.read(cx).text().to_owned();
        if !self.visit.is_statistics() || query.is_empty() {
            return;
        }
        let query = query.into();
        self.go(
            Visit {
                query,
                ..Visit::default()
            },
            cx,
        );
        // Or else the way back would lead here again.
        if let Some(statistics) = self.earlier.last_mut() {
            statistics.query = SharedString::default();
        }
    }

    /// Counts in the background, and then draws the year in review.
    pub fn load_statistics(&mut self, cx: &mut Context<Self>) -> Task<()> {
        // The keys of the books must do nothing here.
        (self.shown, self.values, self.groups) = Default::default();
        self.place = None;
        let (shelf, covers) = (self.newest.clone(), self.covers.clone());
        let (year, goals) = (self.visit.year(), self.settings.saved.goals.clone());
        let days = self.librarian.ask(|library| library.days());
        let svg = cx.svg_renderer();
        cx.spawn(async move |view, cx| {
            let (days, books) = (days.await, shelf.clone());
            let count = async move {
                let today = ZonedDateTime::now().date();
                let found = Statistics::new(&books, &days?, year, &goals, today);
                anyhow::Ok(Arc::new(found))
            };
            let found = cx.background_spawn(count).await;
            let shown = found.as_ref().ok().cloned();
            view.update(cx, |view, cx| view.show_statistics(found, cx))
                .ok();

            let is_drawn = |it: &Arc<Statistics>| year.is_some() && !it.books.is_empty();
            let Some(shown) = shown.filter(is_drawn) else {
                return;
            };
            let draw =
                async move { review::draw(&shown, &shelf, covers.as_deref(), &svg) };
            let review = cx.background_spawn(draw).await;
            view.update(cx, |view, cx| {
                view.forget_review(cx);
                match review {
                    Ok(review) => view.statistics.review = Some(review),
                    Err(error) => view.fail(&error, cx),
                }
                cx.notify();
            })
            .ok();
        })
    }

    fn show_statistics(
        &mut self,
        found: Result<Arc<Statistics>>,
        cx: &mut Context<Self>,
    ) {
        self.is_loaded = true;
        cx.notify();
        let found = match found {
            Ok(found) => found,
            Err(error) => return self.fail(&error, cx),
        };
        let old = self.statistics.found.as_ref().map(|old| old.year);
        if old != Some(found.year) || found.books.is_empty() {
            self.statistics.day = None;
            self.forget_review(cx);
        }
        self.statistics.found = Some(found);
    }

    fn forget_review(&mut self, cx: &mut Context<Self>) {
        if let Some(review) = self.statistics.review.take() {
            cx.drop_image(review, None);
        }
    }

    /// The focus must not stay on what is gone.
    fn show_behind(
        &mut self,
        places: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let filter = places.into_iter().filter(|it| !it.is_empty()).collect();
        let visit = Visit {
            filter,
            ..Visit::default()
        };
        self.go(visit, cx);
        window.focus(&self.books, cx);
    }

    /// Something that leads to the books in all of `places`, if there are any.
    fn figure(
        &self,
        label: String,
        places: Vec<String>,
        has_books: bool,
        theme: Theme,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let id = SharedString::from(format!("{label} {}", places.join(" ")));
        if !has_books {
            let figure = div().id(id).role(Role::Paragraph).aria_label(label);
            return figure.px_2().border_2().border_color(transparent_black());
        }
        let open = cx.listener(move |view, _, window, cx| {
            view.show_behind(places.clone(), window, cx);
        });
        let figure = theme.button(id, label, false).role(Role::Link).h_auto();
        figure.on_click(open)
    }

    pub fn statistics_page(
        &mut self,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let page = div().flex_1().min_h_0().flex().flex_col();
        let Some(found) = self.statistics.found.clone() else {
            return page.track_focus(&self.books);
        };
        let is_wide = self.middle_width(window) >= TWO_COLUMNS;
        // Beside the year in review, which is high.
        let short = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_4()
            .child(self.goals(&found, theme, cx))
            .child(self.ranking(&found, 2, theme, cx))
            .child(self.ranking(&found, 3, theme, cx));
        let rows = [
            vec![self.numbers(&found, theme, cx)],
            vec![
                self.chart(&found, false, theme, cx),
                self.chart(&found, true, theme, cx),
            ],
            self.calendar(&found, theme, window, cx)
                .into_iter()
                .collect(),
            vec![
                self.ranking(&found, 0, theme, cx),
                self.ranking(&found, 1, theme, cx),
            ],
            [short.id("goals")]
                .into_iter()
                .chain(self.review(&found, is_wide, theme, window, cx))
                .collect(),
        ];
        let handles = &self.statistics.rows;
        let focused = handles
            .iter()
            .position(|it| it.contains_focused(window, cx));
        if let Some(row) = focused.filter(|_| window.last_input_was_keyboard()) {
            self.statistics.scroll.scroll_to_item(row);
        }
        let rows = rows.into_iter().zip(handles).map(|(sections, handle)| {
            div()
                .track_focus(handle)
                .flex()
                .when(!is_wide, |row| row.flex_col())
                .gap_4()
                .when(!sections.is_empty(), |row| row.pb_4())
                .children(sections)
        });
        let rows = div()
            .id("statistics page")
            .role(Role::Main)
            .aria_label(TEXTS.statistics)
            .track_scroll(&self.statistics.scroll)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(GAP))
            .children(rows);
        page.track_focus(&self.books)
            .child(self.years(&found, theme, cx))
            .child(rows)
    }

    fn years(&self, found: &Statistics, theme: Theme, cx: &Context<Self>) -> Div {
        let years = found.years.iter().map(|year| Some(*year)).chain([None]);
        let years = years.map(|year| {
            let name = year.map_or(TEXTS.all_years.into(), |year| year.to_string());
            theme
                .button(SharedString::from(&name), name.clone(), found.year == year)
                .role(Role::RadioButton)
                .h(px(28.0))
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.visit = Visit::statistics(year);
                    view.show_books(cx);
                }))
                .child(name)
        });
        let years = div()
            .flex()
            .flex_wrap()
            .gap_1()
            .ml(px(-10.0))
            .children(years);
        div().px(px(GAP)).pb_4().child(years)
    }

    fn numbers(
        &self,
        found: &Statistics,
        theme: Theme,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let read = read_in(found);
        let open = match found.year {
            Some(year) => Kind::Reading.place(&format!("{year:04}")),
            None => read.clone(),
        };
        let rating = found.rating.map(|rating| {
            let rating = format!("{rating:.1}");
            let is_german = TEXTS.language == "de";
            let rating = if is_german {
                rating.replace('.', ",")
            } else {
                rating
            };
            (rating, TEXTS.average_rating)
        });
        let is_open = found.parts.iter().any(|it| it.open > 0);
        let places = [read.clone(), open.clone(), open, read];
        let has_books = !found.books.is_empty();
        let has_books = [has_books, is_open, is_open, has_books];
        let numbers = figures(found).into_iter().chain(rating);
        let numbers = numbers.zip(places).zip(has_books);
        let numbers = numbers.map(|(((number, name), place), has_books)| {
            let label = format!("{number} {name}");
            let large = div()
                .font_family(SERIF)
                .text_size(px(28.0))
                .line_height(px(36.0));
            self.figure(label, vec![place], has_books, theme, cx)
                .flex_1()
                .flex()
                .flex_col()
                .items_start()
                .gap_0()
                .py_1()
                .child(large.child(number))
                .child(div().text_color(theme.muted).child(name))
        });
        let row = div().id("numbers").role(Role::Region);
        row.aria_label(TEXTS.statistics)
            .flex_1()
            .mx(px(-10.0))
            .flex()
            .gap_4()
            .children(numbers)
    }

    /// The pages or books of each month or year.
    fn chart(
        &self,
        found: &Statistics,
        is_pages: bool,
        theme: Theme,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let (title, picture) = match is_pages {
            true => (TEXTS.pages_read, icon!("book-open")),
            false => (TEXTS.books, icon!("library")),
        };
        let amount = |part: &Part| match is_pages {
            true => part.pages as usize,
            false => part.finished,
        };
        let most = found.parts.iter().map(amount).max().unwrap_or(0).max(1);
        let bars = found.parts.iter().map(|part| {
            let amount = amount(part);
            let (kind, books) = match is_pages {
                true => (Kind::Reading, part.open),
                false => (Kind::Finished, part.finished),
            };
            let name = label(Kind::Finished, &part.value);
            let text = format!("{name}: {} {title}", TEXTS.number(amount));
            let tip = SharedString::from(&text);
            let place = kind.place(&part.value);
            // Beside each other there is only room for one number.
            let number = (amount == most).then(|| TEXTS.number(amount));
            let height = CHART_HEIGHT * amount as f32 / most as f32;
            let bar = div()
                .w_full()
                .h(px(height.max(2.0)))
                .rounded_t_sm()
                .bg(theme.accent.alpha(if amount > 0 { 1.0 } else { 0.2 }));
            let short = name.chars().take(if found.year.is_some() { 3 } else { 4 });
            let short: String = short.collect();
            let short_name = div().whitespace_nowrap().text_color(theme.muted);
            self.figure(text, vec![place], books > 0, theme, cx)
                .flex_1()
                .min_w_0()
                .px(px(1.0))
                .flex()
                .flex_col()
                .justify_end()
                .items_center()
                .gap_1()
                .text_xs()
                .tooltip(move |_, cx| cx.new(|_| Tooltip(tip.clone(), theme)).into())
                .child(div().whitespace_nowrap().children(number))
                .child(bar)
                .child(short_name.child(short))
        });
        let bars = div().flex().flex_1().children(bars);
        section(theme, picture, title).child(bars)
    }

    fn calendar(
        &self,
        found: &Statistics,
        theme: Theme,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let first = found.days.first()?.date.weekday().to_monday_zero_offset();
        let first = usize::from(first.unsigned_abs());
        let width = self.middle_width(window) - 2.0 * GAP - 40.0;
        let size = (width / WEEKS - DAY_GAP).clamp(6.0, LARGEST_DAY).floor();
        let most = found.days.iter().map(|day| day.pages).max().unwrap_or(0);
        let place = |index: usize| {
            let (week, day) = ((index + first) / 7, (index + first) % 7);
            [week, day].map(|it| px(it as f32 * (size + DAY_GAP)))
        };
        let days = found.days.iter().enumerate().map(|(index, day)| {
            let [left, top] = place(index);
            let strength = match day.is_reading_day {
                true => 0.3 + 0.7 * day.pages as f32 / most.max(1) as f32,
                false => 0.0,
            };
            let is_chosen = self.statistics.day == Some(index);
            let tip = SharedString::from(day_text(day));
            div()
                .id(index)
                .role(Role::ListBoxOption)
                .aria_label(tip.clone())
                .aria_selected(is_chosen)
                .when(is_chosen, |it| it.aria_active_descendant())
                .absolute()
                .left(left)
                .top(top)
                .size(px(size))
                .rounded_xs()
                .bg(theme.field)
                .when(is_chosen, |it| it.border_2().border_color(theme.text))
                .tooltip(move |_, cx| cx.new(|_| Tooltip(tip.clone(), theme)).into())
                .when(day.open > 0, |it| it.cursor_pointer())
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.open_day(index, window, cx);
                }))
                .child(
                    div()
                        .size_full()
                        .rounded_xs()
                        .bg(theme.accent.alpha(strength)),
                )
        });
        let starts = found.days.iter().enumerate();
        let starts = starts.filter(|(_, day)| day.date.day() == 1);
        let months = starts.zip(TEXTS.months).map(|((index, _), month)| {
            let month: String = month.chars().take(3).collect();
            let [left, _] = place(index);
            let month = div().absolute().left(left).child(month);
            month.text_xs().text_color(theme.muted)
        });
        let chosen = self.statistics.day.and_then(|day| found.days.get(day));
        let chosen = chosen.map(|day| div().pt_2().child(day_text(day)));
        let grid = div()
            .id("calendar")
            .role(Role::ListBox)
            .aria_label(TEXTS.reading_days)
            .track_focus(&self.statistics.calendar)
            .on_key_down(cx.listener(Self::calendar_pressed))
            .focus_visible(move |it| it.border_color(theme.accent))
            .m(px(-6.0))
            .p_1()
            .border_2()
            .rounded_md()
            .border_color(transparent_black());
        let height = 7.0 * (size + DAY_GAP);
        let days = div().relative().h(px(height)).children(days);
        let months = div().relative().h(px(20.0)).children(months);
        let grid = grid.child(months).child(days);
        let calendar = section(theme, icon!("layout-grid"), TEXTS.reading_days);
        Some(calendar.child(grid).children(chosen))
    }

    fn calendar_pressed(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(found) = &self.statistics.found else {
            return;
        };
        let last = found.days.len().saturating_sub(1);
        let step = match event.keystroke.key.as_str() {
            "enter" | "space" => {
                let day = self.statistics.day.unwrap_or(0);
                return self.open_day(day, window, cx);
            }
            "left" => -7,
            "right" => 7,
            "up" => -1,
            "down" => 1,
            "home" => isize::MIN,
            "end" => isize::MAX,
            _ => return,
        };
        let day = self.statistics.day;
        let day = day.map_or(0, |day| day.saturating_add_signed(step));
        self.statistics.day = Some(day.min(last));
        cx.stop_propagation();
        cx.notify();
    }

    fn open_day(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.statistics.day = Some(index);
        cx.notify();
        let found = self.statistics.found.clone();
        let day = found.as_ref().and_then(|it| it.days.get(index));
        if let Some(day) = day.filter(|day| day.open > 0) {
            let place = Kind::Reading.place(&day.date.to_string());
            self.show_behind(vec![place], window, cx);
        }
    }

    /// The most frequent authors, languages and so on.
    fn ranking(
        &self,
        found: &Statistics,
        place: usize,
        theme: Theme,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let kind = [Kind::Category, Kind::Author, Kind::Language, Kind::Rating][place];
        let values = &found.values[place];
        let most = values.iter().map(|it| it.count).max().unwrap_or(1);
        let line = |entry: &Entry| {
            let name = label(kind, &entry.label);
            let count = TEXTS.number(entry.count);
            let places = vec![read_in(found), entry.place()];
            let share = entry.count as f32 / most as f32;
            let count_text = div().w(px(40.0)).flex_none().text_right();
            self.figure(format!("{name}, {count}"), places, true, theme, cx)
                .mx(px(-10.0))
                .h(px(32.0))
                .child(div().flex_1().min_w_0().truncate().child(name))
                .child(bar(share, theme).w(px(96.0)).flex_none())
                .child(count_text.text_color(theme.muted).child(count))
        };
        let nothing = values.is_empty().then(|| note(theme, TEXTS.nothing_known));
        section(theme, picture(kind), TEXTS.kinds(kind))
            .children(values.iter().take(VALUES).map(line))
            .children(nothing)
    }

    fn goals(
        &self,
        found: &Statistics,
        theme: Theme,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let goals = found.goals.iter().map(|goal| self.goal(goal, theme, cx));
        let add = text_button(theme, "add goal", TEXTS.add_goal);
        let add = add.on_click(cx.listener(|view, event: &ClickEvent, window, cx| {
            view.open_menu_at(Menu::Goals, event.position(), window, cx);
        }));
        section(theme, icon!("circle-check"), TEXTS.goals)
            .children(goals)
            .child(div().flex().ml(px(-10.0)).child(add))
    }

    fn goal(&self, goal: &Goal, theme: Theme, cx: &Context<Self>) -> Div {
        let (name, text) = (self.goal_name(&goal.place), goal_text(goal));
        let today = ZonedDateTime::now().date();
        let places = match goal.place.as_str() {
            PAGES_A_DAY => vec![Kind::Reading.place(&today.to_string())],
            place => vec![
                Kind::Finished.place(&today.year().to_string()),
                place.into(),
            ],
        };
        let share = goal.done as f32 / goal.amount.max(1) as f32;
        let id = |action: &str| SharedString::from(format!("{action} {}", goal.place));
        let (edited, removed) = (goal.place.clone(), goal.place.clone());
        let amount = goal.amount.to_string();
        let edit = theme.icon_button(
            id("edit goal"),
            format!("{}: {name}", TEXTS.edit),
            icon!("pencil-line"),
            false,
        );
        let edit =
            edit.on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
                view.menu.at = Some(event.position());
                view.ask_for_amount(&edited, &amount, window, cx);
            }));
        let remove = theme.icon_button(
            id("remove goal"),
            format!("{}: {name}", TEXTS.remove_goal),
            icon!("trash"),
            false,
        );
        let remove = remove.on_click(cx.listener(move |view, _, window, cx| {
            view.set_goal(&removed, None, window, cx);
            window.focus(&view.books, cx);
        }));
        let figure = self
            .figure(format!("{name}: {text}"), places, goal.done > 0, theme, cx)
            .flex_1()
            .min_w_0()
            .py_1()
            .flex()
            .flex_col()
            .items_start()
            .gap_1()
            .child(div().w_full().truncate().child(name))
            .child(bar(share, theme).w_full())
            .child(div().text_xs().text_color(theme.muted).child(text));
        let row = div().mx(px(-10.0)).pb_2().flex().items_center();
        row.child(figure).child(edit).child(remove)
    }

    fn goal_name(&self, place: &str) -> SharedString {
        if let Some((kind, value)) = Kind::of(place) {
            return self.name_of(kind, value);
        }
        let list = self.places.iter().find(|it| it.field == place);
        match place {
            PAGES_A_DAY => TEXTS.pages_a_day.into(),
            "" => TEXTS.books_a_year.into(),
            _ => list.map_or_else(
                || place.trim_start_matches("list:").to_owned().into(),
                |it| it.name.clone(),
            ),
        }
    }

    /// Everything without a goal.
    pub fn goal_choices(&self, theme: Theme, cx: &Context<Self>) -> Vec<AnyElement> {
        let lists = self.places.iter().map(|it| it.field.to_string());
        let lists = lists.filter(|it| it.starts_with("list:"));
        let found = self.statistics.found.iter();
        let categories = found.flat_map(|it| it.categories.iter().map(Entry::place));
        let places = [PAGES_A_DAY.into(), String::new()].into_iter();
        let places = places.chain(lists).chain(categories);
        let goals = &self.settings.saved.goals;
        let places = places.filter(|place| !goals.contains_key(place));
        let choices = places.map(|place| {
            let (id, name) = (SharedString::from(&place), self.goal_name(&place));
            choice(id, name, None, false, theme)
                .role(Role::MenuItem)
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.ask_for_amount(&place, "", window, cx);
                }))
                .into_any_element()
        });
        choices.collect()
    }

    fn ask_for_amount(
        &mut self,
        place: &str,
        amount: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.menu.list = place.to_owned().into();
        self.statistics.amount.update(cx, |field, cx| {
            field.clear(cx);
            field.update(amount, cx);
        });
        self.open_choice(Menu::Amount, window, cx);
    }

    pub fn amount_field(&self, theme: Theme) -> Vec<AnyElement> {
        let name = div().px_2().pb_1().text_color(theme.muted);
        let name = name.child(self.goal_name(&self.menu.list));
        let field = self.statistics.amount.clone();
        vec![name.into_any_element(), field.into_any_element()]
    }

    fn amount_given(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.statistics.amount.read(cx).text().trim().to_owned();
        self.close_choice(window, cx);
        if text.is_empty() {
            return;
        }
        match text.parse() {
            Ok(amount) if amount > 0 => {
                let place = self.menu.list.clone();
                self.set_goal(&place, Some(amount), window, cx);
            }
            _ => self.show_problem(TEXTS.wrong_number, cx),
        }
    }

    fn set_goal(
        &mut self,
        place: &str,
        amount: Option<u32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let change = |settings: &mut Settings| {
            settings.goals.remove(place);
            let goal = amount.map(|amount| (place.to_owned(), amount));
            settings.goals.extend(goal);
        };
        self.change_settings(change, window, cx, |_, _, _| ());
        self.show_books(cx);
    }

    /// A list has another name now. Of a deleted one it stays, which can be undone.
    pub fn rename_goal(
        &mut self,
        list: &str,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(amount) = self.settings.saved.goals.remove(list) {
            let place = library::list(name).0;
            self.set_goal(&place, Some(amount), window, cx);
        }
    }

    fn review(
        &self,
        found: &Statistics,
        is_wide: bool,
        theme: Theme,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let picture = self.statistics.review.clone()?;
        let year = found.year?;
        let save = text_button(theme, "save review", TEXTS.save_picture);
        let save = save.on_click(cx.listener(move |view, _, window, cx| {
            view.save_review(year, window, cx);
        }));
        let size = picture.size(0);
        let ratio = i32::from(size.width) as f32 / i32::from(size.height) as f32;
        let row = self.middle_width(window) - 2.0 * GAP;
        let column = if is_wide { row / 2.0 - 8.0 } else { row };
        let width = REVIEW_WIDTH.min(column - 40.0);
        let shown = div()
            .id("review")
            .role(Role::Image)
            .aria_label(format!("{} {year}", TEXTS.year_in_review))
            .w(px(width))
            .h(px(width / ratio))
            .rounded_md()
            .border_1()
            .border_color(theme.hairline())
            .child(img(picture).size_full().rounded_md());
        let review = section(theme, icon!("star"), TEXTS.year_in_review);
        let review = review.child(shown);
        let review = review.child(div().pt_2().flex().ml(px(-10.0)).child(save));
        // As wide as what is beside it, which has no edge of its own.
        let column = div().id("review column").flex_1().min_w_0().flex();
        Some(column.child(review))
    }

    fn save_review(&mut self, year: i16, window: &mut Window, cx: &mut Context<Self>) {
        let Some(picture) = self.statistics.review.clone() else {
            return;
        };
        let folder = dirs::picture_dir().or_else(dirs::home_dir);
        let name = format!("Shelf {year}.png");
        let path = cx.prompt_for_new_path(&folder.unwrap_or_default(), Some(&name));
        let path = async { path.await.unwrap_or(Ok(None)) };
        self.after(path, window, cx, |view, path, window, cx| {
            let Some(path) = path else {
                return;
            };
            let message = format!("{}: {}", TEXTS.exported, path.display());
            let save = cx.background_spawn(async move { review::save(&picture, &path) });
            view.after(save, window, cx, |view, (), _, cx| {
                view.show_for_a_moment(Message::Done(message.into()), cx);
            });
        });
    }
}

/// Where the finished books are.
fn read_in(found: &Statistics) -> String {
    match found.year {
        Some(year) => Kind::Finished.place(&format!("{year:04}")),
        None => Kind::Shelf.place("Read"),
    }
}

fn day_text(day: &Day) -> String {
    let date = day.date.strftime(TEXTS.date_format);
    let pages = TEXTS.number(day.pages as usize);
    match day.pages {
        0 => date.to_string(),
        _ => format!("{date}: {pages} {}", TEXTS.of_pages),
    }
}

fn goal_text(goal: &Goal) -> String {
    let done = format!("{} / {}", TEXTS.number(goal.done), goal.amount);
    if goal.place == PAGES_A_DAY {
        let (today, reached) = (TEXTS.today, TEXTS.days_reached);
        return format!("{done} {today} · {} {reached}", goal.reached);
    }
    let state = match goal.ahead {
        _ if goal.done >= goal.amount as usize => TEXTS.goal_reached.into(),
        0 => TEXTS.on_track.into(),
        ahead if ahead > 0 => format!("{ahead} {}", TEXTS.ahead),
        behind => format!("{} {}", -behind, TEXTS.behind),
    };
    format!("{done} · {state}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        folders::Folders,
        library_view::tests::{open, titles, wait},
        places::BACK_KEY,
    };
    use gpui::{Point, TestAppContext, VisualTestContext};
    use jiff::Timestamp;
    use serde_json::json;
    use tempfile::TempDir;

    /// Two books, of which `Momo` was finished today, and the page about them.
    fn open_page(
        cx: &mut TestAppContext,
    ) -> (TempDir, Entity<LibraryView>, VisualTestContext) {
        let (folder, view, mut cx) = open(["Momo", "Emma"], cx);
        let now = Timestamp::now().as_millisecond();
        // Names come from files, which can have anything in them.
        let author = "Michael\u{0}\u{1b}\u{ffff} ]]> & <Ende>";
        let set = json!({ "shelf": "Read", "started": now, "finished": now,
            "author": author, "language": "de", "list:summer": "Summer" });
        view.update_in(&mut cx, |view, window, cx| {
            view.chosen = Some("book:0".into());
            view.change(set, window, cx);
        });
        wait(&view, &mut cx, |view| {
            view.newest.books.iter().any(|it| it.finished > 0)
        });
        view.update(&mut cx, |view, cx| view.open_place(STATISTICS.into(), cx));
        wait(&view, &mut cx, |view| view.statistics.review.is_some());
        (folder, view, cx)
    }

    #[gpui::test]
    fn figures_lead_to_their_books_and_back(cx: &mut TestAppContext) {
        let (_folder, view, mut cx) = open_page(cx);
        let cx = &mut cx;
        view.update_in(cx, |view, window, cx| {
            window.focus(&view.statistics.calendar, cx);
        });
        cx.simulate_keystrokes("end home down");
        assert_eq!(view.read_with(cx, |view, _| view.statistics.day), Some(1));
        let today = usize::from(ZonedDateTime::now().date().day_of_year().unsigned_abs());
        view.update(cx, |view, _| view.statistics.day = Some(today - 1));
        cx.simulate_keystrokes("enter");
        wait(&view, cx, |view| titles(view) == ["Momo"]);

        // The focus is on the books now, so the keys go on working.
        cx.simulate_keystrokes(BACK_KEY);
        wait(&view, cx, |view| {
            view.visit.is_statistics() && view.shown.is_empty()
        });
        cx.simulate_keystrokes(secondary!("f"));
        cx.simulate_input("em");
        wait(&view, cx, |view| titles(view) == ["Emma"]);
        cx.simulate_keystrokes(BACK_KEY);
        wait(&view, cx, |view| {
            view.visit.is_statistics() && view.shown.is_empty()
        });
    }

    #[gpui::test]
    fn keeps_goals_on_this_computer(cx: &mut TestAppContext) {
        let (folder, view, mut cx) = open_page(cx);
        let cx = &mut cx;
        let goals = || Settings::read(&Folders::inside(folder.path()).settings()).goals;
        view.update_in(cx, |view, window, cx| {
            view.open_menu_at(Menu::Goals, Point::default(), window, cx);
            view.ask_for_amount("list:summer", "", window, cx);
        });
        cx.simulate_input("4");
        cx.simulate_keystrokes("enter");
        wait(&view, cx, |view| {
            let found = view.statistics.found.as_ref();
            found.is_some_and(|it| it.goals.iter().any(|goal| goal.done == 1))
        });
        wait(&view, cx, |_| goals().get("list:summer") == Some(&4));

        view.update_in(cx, |view, window, cx| {
            view.menu.list = "list:summer".into();
            view.ask_for_name("Winter", window, cx);
            view.name_given(window, cx);
        });
        wait(&view, cx, |_| goals().get("list:winter") == Some(&4));

        view.update_in(cx, |view, window, cx| {
            view.menu.at = Some(Point::default());
            view.ask_for_amount("list:winter", "4", window, cx);
        });
        cx.simulate_input("x");
        cx.simulate_keystrokes("enter");
        assert!(view.read_with(cx, |view, _| {
            matches!(view.message, Some(Message::Failed(_)))
        }));
        view.update_in(cx, |view, window, cx| {
            view.set_goal("list:winter", None, window, cx);
        });
        wait(&view, cx, |_| goals().is_empty());
    }

    #[gpui::test]
    fn saves_the_year_in_review(cx: &mut TestAppContext) {
        let (folder, view, mut cx) = open_page(cx);
        let cx = &mut cx;
        let path = folder.path().join("year");
        view.update_in(cx, |view, window, cx| view.save_review(2026, window, cx));
        cx.platform()
            .simulate_new_path_selection(|_| Some(path.clone()));
        wait(&view, cx, |view| {
            matches!(view.message, Some(Message::Done(_)))
        });
        let bytes = std::fs::read(path).unwrap();
        let picture = image::load_from_memory(&bytes).unwrap().into_rgb8();
        assert_eq!(picture.width(), 1080);
        assert_eq!(picture.get_pixel(0, 0).0, [0xf8, 0xf4, 0xeb]);
    }
}
