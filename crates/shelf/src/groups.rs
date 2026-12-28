// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

//! Books under headings, by what they are sorted by.

use crate::{
    books::Layout,
    library_view::LibraryView,
    places::label,
    texts::TEXTS,
    theme::{GAP, SERIF, Theme},
};
use gpui::{
    Div, ListOffset, Role, ScrollStrategy, SharedString, Stateful, div, prelude::*, px,
};
use jiff::{Timestamp, tz::TimeZone};
use library::{Book, Kind, Order, plain};
use std::ops::Range;

/// Those from `start` up to the next group.
pub struct Group {
    name: SharedString,
    start: usize,
}

/// A row of the covers or the table.
pub enum Line {
    /// Of the group with this number.
    Heading(usize),
    /// Books by their places in `shown`.
    Books(Range<usize>),
}

pub fn group<'a>(books: impl Iterator<Item = &'a Book>, order: Order) -> Vec<Group> {
    let mut groups = Vec::<Group>::new();
    for (start, book) in books.enumerate() {
        let name = heading_of(book, order);
        if groups.last().is_none_or(|last| last.name != name) {
            groups.push(Group { name, start });
        }
    }
    groups
}

fn heading_of(book: &Book, order: Order) -> SharedString {
    let or = |text: &str, name: SharedString| match text.is_empty() {
        true => TEXTS.without(order).into(),
        false => name,
    };
    let known = |number: i64, name: SharedString| match number > 0 {
        true => name,
        false => TEXTS.without(order).into(),
    };
    let number = |kind, number: i64| known(number, label(kind, &number.to_string()));
    match order {
        Order::Title => {
            let first = plain(&book.title).chars().next();
            let letter = first.filter(|it| it.is_alphabetic());
            letter.map_or("#".into(), |it| it.to_uppercase().to_string().into())
        }
        Order::Author => {
            let first = book.authors().next().unwrap_or_default();
            or(first, first.to_owned().into())
        }
        Order::Shelf => label(Kind::Shelf, &book.shelf),
        Order::Series => or(&book.series, SharedString::from(&book.series)),
        Order::Language => or(book.spoken(), label(Kind::Language, book.spoken())),
        Order::Year => number(Kind::Decade, book.year / 10 * 10),
        Order::Rating => number(Kind::Rating, book.rating),
        Order::Pages => number(Kind::Length, book.length()),
        Order::Added => known(book.added, month(book.added)),
        Order::Finished => known(book.finished, month(book.finished)),
    }
}

fn month(time: i64) -> SharedString {
    let time = Timestamp::from_millisecond(time).unwrap_or_default();
    let day = time.to_zoned_datetime(TimeZone::system());
    let month = TEXTS.months[usize::from(day.month().unsigned_abs()) - 1];
    format!("{month} {}", day.year()).into()
}

impl LibraryView {
    fn books_in_a_line(&self) -> usize {
        match self.layout {
            Layout::Covers => self.columns,
            Layout::Table => 1,
        }
    }

    /// The places of the books in a group. Without headings all are in one.
    fn group_places(&self, group: usize) -> Range<usize> {
        let start = self.groups.get(group).map_or(0, |it| it.start);
        let next = self.groups.get(group + 1);
        start..next.map_or(self.shown.len(), |it| it.start)
    }

    /// The groups with the line where each of them starts.
    fn starts(&self) -> impl Iterator<Item = (usize, usize)> {
        let heading = usize::from(!self.groups.is_empty());
        let mut next = 0;
        (0..self.groups.len().max(1)).map(move |group| {
            let books = self.group_places(group).len();
            let start = next;
            next += heading + books.div_ceil(self.books_in_a_line());
            (group, start)
        })
    }

    pub fn line_count(&self) -> usize {
        let (group, start) = self.starts().last().unwrap_or_default();
        let books = self.group_places(group).len();
        let heading = usize::from(!self.groups.is_empty());
        start + heading + books.div_ceil(self.books_in_a_line())
    }

    pub fn lines(&self, numbers: Range<usize>) -> Vec<Line> {
        let has_headings = !self.groups.is_empty();
        let columns = self.books_in_a_line();
        let starts: Vec<_> = self.starts().collect();
        let line = |number: usize| {
            let found = starts.partition_point(|(_, start)| *start <= number);
            let (group, start) = starts[found.saturating_sub(1)];
            if has_headings && number == start {
                return Line::Heading(group);
            }
            let books = self.group_places(group);
            let row = number - start - usize::from(has_headings);
            let first = (books.start + row * columns).min(books.end);
            Line::Books(first..(first + columns).min(books.end))
        };
        numbers.map(line).collect()
    }

    pub fn line_of(&self, place: usize) -> usize {
        let has_headings = usize::from(!self.groups.is_empty());
        let mut starts = self.starts();
        let found = starts.find(|(group, _)| self.group_places(*group).contains(&place));
        let (group, start) = found.unwrap_or_default();
        let row = (place - self.group_places(group).start) / self.books_in_a_line();
        start + has_headings + row
    }

    /// The book above or below another one, also across a heading.
    pub fn place_beside(&self, place: usize, is_below: bool) -> usize {
        let line = self.line_of(place);
        let column = match self.lines(line..line + 1).pop() {
            Some(Line::Books(books)) => place - books.start,
            _ => 0,
        };
        let count = self.line_count();
        // At most one heading is between two rows of books.
        let near = match is_below {
            true => (line + 1).min(count)..(line + 3).min(count),
            false => line.saturating_sub(2)..line,
        };
        let books = self.lines(near).into_iter().filter_map(|line| match line {
            Line::Books(books) => Some(books),
            Line::Heading(_) => None,
        });
        let books: Vec<_> = books.collect();
        let row = if is_below {
            books.first()
        } else {
            books.last()
        };
        row.map_or(place, |row| (row.start + column).min(row.end - 1))
    }

    /// Covers under headings are the only rows of different heights.
    pub fn has_uneven_lines(&self) -> bool {
        self.layout == Layout::Covers && !self.groups.is_empty()
    }

    pub fn scroll_to_line(&self, line: usize, strategy: ScrollStrategy) {
        if !self.has_uneven_lines() {
            return self.scroll.scroll_to_item(line, strategy);
        }
        match strategy {
            ScrollStrategy::Nearest => self.uneven.scroll_to_reveal_item(line),
            _ => self.uneven.scroll_to(ListOffset {
                item_ix: line,
                offset_in_item: px(0.0),
            }),
        }
    }

    pub fn scroll_to_top(&self) {
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.uneven.scroll_to(ListOffset::default());
        self.notes.scroll_to_top();
    }

    /// Has to know of other lines, but stays where it is.
    pub fn renew_lines(&self) {
        let top = self.uneven.logical_scroll_top();
        self.uneven.reset(self.line_count());
        self.uneven.scroll_to(top);
    }

    pub fn heading(&self, group: usize, theme: Theme) -> Stateful<Div> {
        let name = self.groups[group].name.clone();
        let count = TEXTS.number(self.group_places(group).len());
        let muted = div().text_xs().text_color(theme.muted).child(count);
        div()
            .id(("group", group))
            .role(Role::Heading)
            .aria_label(name.clone())
            .px(px(GAP))
            .flex()
            .items_baseline()
            .gap_3()
            .child(div().font_family(SERIF).text_lg().truncate().child(name))
            .child(muted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library_view::tests::{open, titles, wait};
    use gpui::TestAppContext;

    #[gpui::test]
    fn moves_through_groups_by_keyboard(cx: &mut TestAppContext) {
        let books = ["Asterix", "Ätna", "Amok", "Beowulf", "1984"];
        let (_folder, view, mut cx) = open(books, cx);
        let cx = &mut cx;
        view.update_in(cx, |view, window, cx| {
            view.is_grouped = true;
            view.sort_by(Order::Title, window, cx);
        });
        wait(&view, cx, |view| view.groups.len() == 3);
        let names = view.read_with(cx, |view, _| {
            let names = view.groups.iter().map(|it| it.name.to_string());
            names.collect::<Vec<_>>()
        });
        assert_eq!(names, ["#", "A", "B"]);
        for layout in [Layout::Covers, Layout::Table] {
            view.update(cx, |view, cx| view.show_as(layout, cx));
            cx.run_until_parked_with_frame();
            view.update_in(cx, |view, window, cx| {
                window.focus(&view.books, cx);
                view.choose(0, window, cx);
                let lines = view.line_count();
                assert_eq!(view.line_of(4), lines - 1);
                assert!(matches!(view.lines(0..1)[0], Line::Heading(0)));
            });
            cx.simulate_keystrokes("down");
            assert_eq!(view.read_with(cx, |view, _| view.place), Some(1));
            cx.simulate_keystrokes("end up");
            let place = view.read_with(cx, |view, _| view.place).unwrap();
            assert!((1..=3).contains(&place), "in the group before");
        }

        // Again the same order turns it around.
        view.update_in(cx, |view, window, cx| {
            view.sort_by(Order::Title, window, cx)
        });
        wait(&view, cx, |view| titles(view)[0] == "Beowulf");
    }
}
