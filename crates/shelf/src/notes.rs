// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

//! All highlights, notes and bookmarks, under the books they belong to.

use crate::{
    library_view::LibraryView,
    reader::{MARK_COLORS, Request},
    settings::text_button,
    texts::TEXTS,
    theme::{GAP, SERIF, Theme, icon},
};
use gpui::{
    AnyElement, Context, Div, ListAlignment, ListState, Rgba, Role, SharedString, Window,
    div, list, prelude::*, px, rgb,
};
use library::{Library, Note, NoteKind, markdown};
use serde_json::Map;
use std::collections::HashSet;

/// Its place in the sidebar.
pub const NOTES: &str = "notes";
/// Longer lines are hard to read.
const WIDTH: f32 = 720.0;
const LINES: usize = 8;

enum Line {
    /// By the place of its first note in `found`.
    Book(usize),
    Note(usize),
}

pub struct Notes {
    found: Vec<Note>,
    lines: Vec<Line>,
    list: ListState,
    /// Of the highlights that are shown, all if it is empty.
    colors: HashSet<&'static str>,
}

impl Default for Notes {
    fn default() -> Notes {
        Notes {
            found: Vec::new(),
            lines: Vec::new(),
            list: ListState::new(0, ListAlignment::Top, px(400.0)),
            colors: HashSet::new(),
        }
    }
}

impl Notes {
    pub fn count(&self) -> usize {
        self.found.len()
    }

    fn show(&mut self, found: Vec<Note>) {
        self.lines.clear();
        for (number, note) in found.iter().enumerate() {
            let last = number.checked_sub(1).map(|last| &found[last]);
            if last.is_none_or(|last| last.book != note.book) {
                self.lines.push(Line::Book(number));
            }
            self.lines.push(Line::Note(number));
        }
        self.found = found;
        let top = self.list.logical_scroll_top();
        self.list.reset(self.lines.len());
        self.list.scroll_to(top);
    }

    pub fn scroll_to_top(&self) {
        self.list.scroll_to(Default::default());
    }
}

impl LibraryView {
    pub fn find_notes(&mut self, cx: &mut Context<Self>) {
        let query = self.search.read(cx).text().to_owned();
        let colors = self.notes.colors.clone();
        let work = move |library: &mut Library| {
            let mut notes = library.notes(&query)?;
            notes.retain(|it| colors.is_empty() || colors.contains(it.color.as_str()));
            Ok(notes)
        };
        let answer = self.librarian.ask(work);
        self.searching = cx.spawn(async move |view, cx| {
            let answer = answer.await;
            view.update(cx, |view, cx| {
                match answer {
                    Ok(found) => view.notes.show(found),
                    Err(error) => view.fail(&error, cx),
                }
                view.is_loaded = true;
                cx.notify();
            })
            .ok();
        });
    }

    fn open_note(&mut self, number: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(note) = self.notes.found.get(number) else {
            return;
        };
        let (book, position) = (note.book.clone(), note.position.clone());
        self.save_details(window, cx);
        self.message = None;
        let work = move |library: &mut Library| {
            let request = match position.is_null() {
                true => None,
                false => Request::new(library, book.clone())?,
            };
            Ok((book, request.map(|it| it.at(position))))
        };
        self.ask(
            window,
            cx,
            work,
            |view, (book, request), window, cx| match request {
                Some(request) => view.open(Some(request), window, cx),
                None => view.open_book(book, Map::new(), window, cx),
            },
        );
    }

    /// Those that are shown, or only those of one book.
    fn export_notes(
        &mut self,
        book: Option<&Note>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let notes = self.notes.found.iter();
        let notes = notes.filter(|it| book.is_none_or(|book| book.book == it.book));
        let text = markdown(&notes.cloned().collect::<Vec<_>>());
        let name = book.map_or(TEXTS.notes, |book| &book.title);
        let name = name.replace(['/', '\\', ':', '*', '?', '"', '<', '>', '|'], " ");
        self.export(&format!("{name}.md"), |_| Ok(text), window, cx);
    }

    pub fn note_list(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let middle = div().track_focus(&self.books).flex_1().min_h_0();
        let colors = MARK_COLORS.iter().zip(TEXTS.colors());
        let colors = colors.map(|((name, color), label)| {
            let is_chosen = self.notes.colors.contains(name);
            theme
                .button(*name, label, is_chosen)
                .on_click(cx.listener(|view, _, _, cx| {
                    let colors = &mut view.notes.colors;
                    if !colors.remove(name) {
                        colors.insert(name);
                    }
                    view.notes.scroll_to_top();
                    view.find_notes(cx);
                }))
                .child(div().size(px(16.0)).rounded_full().bg(rgb(*color)))
        });
        let export = text_button(theme, "export notes", TEXTS.export_notes);
        let export = export.on_click(cx.listener(|view, _, window, cx| {
            view.export_notes(None, window, cx);
        }));
        let has_notes = !self.notes.found.is_empty();
        let tools = div()
            .flex()
            .items_center()
            .pl(px(GAP - 10.0))
            .pr(px(GAP - 10.0))
            .pb_2()
            .children(colors)
            .child(div().flex_1())
            .children(has_notes.then_some(export));
        let is_all = self.notes.colors.is_empty();
        let shown = match has_notes {
            true => list(
                self.notes.list.clone(),
                cx.processor(move |view, line: usize, _, cx| view.line(line, theme, cx)),
            )
            .size_full()
            .into_any_element(),
            false => {
                let is_all = is_all && self.search.read(cx).text().is_empty();
                let hint = if is_all {
                    TEXTS.no_notes
                } else {
                    TEXTS.nothing
                };
                let hint = div().px(px(GAP)).text_color(theme.muted).child(hint);
                hint.into_any_element()
            }
        };
        let area = div().flex_1().min_h_0().flex().flex_col();
        area.child(tools).child(middle.child(shown))
    }

    fn line(&self, line: usize, theme: Theme, cx: &Context<Self>) -> AnyElement {
        let row = match self.notes.lines.get(line) {
            Some(Line::Book(note)) => self.note_book(*note, theme, cx),
            Some(Line::Note(note)) => self.note(*note, theme, cx),
            None => div(),
        };
        div()
            .px(px(GAP))
            .child(row.max_w(px(WIDTH)))
            .into_any_element()
    }

    fn note_book(&self, number: usize, theme: Theme, cx: &Context<Self>) -> Div {
        let note = &self.notes.found[number];
        let title = SharedString::from(&note.title);
        let author = SharedString::from(&note.author);
        let name = div()
            .flex_1()
            .min_w_0()
            .child(div().font_family(SERIF).text_xl().child(title.clone()))
            .child(div().text_xs().text_color(theme.muted).child(author));
        let export = icon!("download");
        let export = theme
            .icon_button(("export", number), TEXTS.export_notes, export, false)
            .on_click(cx.listener(move |view, _, window, cx| {
                let note = view.notes.found.get(number).cloned();
                view.export_notes(note.as_ref(), window, cx);
            }));
        let heading = div().id(("book", number)).role(Role::Heading);
        let heading = heading.aria_label(title).flex_1().min_w_0().child(name);
        div()
            .pt_5()
            .pb_2()
            .flex()
            .items_center()
            .child(heading)
            .child(export)
    }

    fn note(&self, number: usize, theme: Theme, cx: &Context<Self>) -> Div {
        let note = &self.notes.found[number];
        let small = |picture| icon(picture, theme.muted).size(px(16.0));
        let sign = match note.kind {
            NoteKind::Highlight => {
                let bar = div().w(px(3.0)).h_full().rounded_xs();
                bar.bg(color_of(&note.color)).into_any_element()
            }
            NoteKind::Bookmark => small(icon!("bookmark")).into_any_element(),
            NoteKind::Book => small(icon!("notebook-pen")).into_any_element(),
        };
        let text = |text: &str| {
            let text = div().child(SharedString::from(text));
            text.line_clamp(LINES).text_ellipsis()
        };
        let marked = (!note.text.is_empty())
            .then(|| text(&note.text).font_family(SERIF).line_height(px(24.0)));
        let written = (!note.note.is_empty()).then(|| text(&note.note));
        let place = [Some(note.chapter.clone()), note.percent()];
        let place = place.into_iter().flatten().filter(|it| !it.is_empty());
        let place = place.collect::<Vec<_>>().join(" · ");
        let place = (!place.is_empty()).then(|| {
            let place = div().text_xs().child(place);
            place.text_color(theme.muted)
        });
        let label = if note.text.is_empty() {
            &note.note
        } else {
            &note.text
        };
        let content = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_1()
            .children(marked)
            .children(written)
            .children(place);
        let button = theme
            .button(("note", number), SharedString::from(label), false)
            .h_auto()
            .py_2()
            .ml(px(-10.0))
            .items_start()
            .on_click(cx.listener(move |view, _, window, cx| {
                view.open_note(number, window, cx);
            }))
            .child(div().w(px(16.0)).self_stretch().flex_none().child(sign))
            .child(content);
        div().child(button)
    }
}

fn color_of(name: &str) -> Rgba {
    let color = MARK_COLORS.iter().find(|(known, _)| *known == name);
    rgb(color.unwrap_or(&MARK_COLORS[0]).1)
}
