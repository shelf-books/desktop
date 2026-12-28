// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use crate::theme::{Theme, icon};
use gpui::{
    Action, App, Bounds, ClipboardItem, ClipboardKind, Context, CursorStyle,
    ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle,
    HighlightStyle, KeyBinding, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels,
    Point, Role, SharedString, StyledText, TextLayout, UTF16Selection, UnderlineStyle,
    Window, actions, canvas, div, fill, point, prelude::*, px, size,
};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy, PartialEq)]
enum To {
    Left,
    Right,
    WordLeft,
    WordRight,
    Up,
    Down,
    Start,
    End,
}

#[derive(Clone, PartialEq, Action)]
#[action(namespace = field, no_json)]
struct Go(To);

#[derive(Clone, PartialEq, Action)]
#[action(namespace = field, no_json)]
struct Select(To);

#[derive(Clone, PartialEq, Action)]
#[action(namespace = field, no_json)]
struct Erase(To);

actions!(field, [SelectAll, Copy, Cut, Paste, Enter]);

pub fn bind_keys(cx: &mut App) {
    let within = Some("Field");
    let moves = [
        ("left", "shift-left", To::Left),
        ("right", "shift-right", To::Right),
        ("up", "shift-up", To::Up),
        ("down", "shift-down", To::Down),
        ("home", "shift-home", To::Start),
        ("end", "shift-end", To::End),
        ("ctrl-left", "ctrl-shift-left", To::WordLeft),
        ("ctrl-right", "ctrl-shift-right", To::WordRight),
    ];
    // Elsewhere, Alt with an arrow goes back to the last page.
    let on_macos = [
        ("alt-left", "alt-shift-left", To::WordLeft),
        ("alt-right", "alt-shift-right", To::WordRight),
    ];
    let on_macos = on_macos.into_iter().filter(|_| cfg!(target_os = "macos"));
    for (go, select, to) in moves.into_iter().chain(on_macos) {
        cx.bind_keys([
            KeyBinding::new(go, Go(to), within),
            KeyBinding::new(select, Select(to), within),
        ]);
    }
    cx.bind_keys([
        KeyBinding::new("backspace", Erase(To::Left), within),
        KeyBinding::new("delete", Erase(To::Right), within),
        KeyBinding::new("ctrl-backspace", Erase(To::WordLeft), within),
        KeyBinding::new("ctrl-delete", Erase(To::WordRight), within),
        KeyBinding::new("alt-backspace", Erase(To::WordLeft), within),
        KeyBinding::new(secondary!("a"), SelectAll, within),
        KeyBinding::new(secondary!("c"), Copy, within),
        KeyBinding::new(secondary!("x"), Cut, within),
        KeyBinding::new(secondary!("v"), Paste, within),
        KeyBinding::new("enter", Enter, within),
    ]);
}

pub enum FieldEvent {
    Changed,
    /// Enter was pressed or the focus went elsewhere.
    Done,
}

/// Text that can be edited. It wraps, also if it is only one paragraph, and looks like
/// a field only while it is used.
pub struct Field {
    pub focus: FocusHandle,
    label: &'static str,
    /// Shown while there is no text.
    hint: &'static str,
    role: Role,
    text: String,
    saved: String,
    /// Where the selection starts. It ends at the cursor, which can be before it.
    anchor: usize,
    cursor: usize,
    /// What an input method, such as for Japanese, has not finished yet.
    composed: Option<Range<usize>>,
    layout: TextLayout,
    /// If it is not that of the window.
    pub theme: Option<Theme>,
}

impl EventEmitter<FieldEvent> for Field {}

impl Field {
    pub fn new(
        label: &'static str,
        hint: &'static str,
        role: Role,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle().tab_stop(true);
        let done = |_: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
            cx.emit(FieldEvent::Done)
        };
        cx.on_blur(&focus, window, done).detach();
        Self {
            focus,
            label,
            hint,
            role,
            text: String::new(),
            saved: String::new(),
            anchor: 0,
            cursor: 0,
            composed: None,
            layout: TextLayout::default(),
            theme: None,
        }
    }

    pub fn label(&self) -> &'static str {
        self.label
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// The text, if it is another one than the last saved.
    pub fn unsaved(&self) -> Option<&str> {
        (self.text != self.saved).then_some(&self.text)
    }

    pub fn mark_saved(&mut self) {
        self.saved.clone_from(&self.text);
    }

    /// Shows what is saved now, unless the user is changing it.
    pub fn update(&mut self, saved: &str, cx: &mut Context<Self>) {
        let is_edited = self.unsaved().is_some();
        self.saved = saved.into();
        if !is_edited {
            self.revert(cx);
        }
    }

    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        self.anchor = 0;
        self.select(self.text.len(), cx);
    }

    pub fn revert(&mut self, cx: &mut Context<Self>) {
        if self.unsaved().is_some() {
            self.replace(0..self.text.len(), &self.saved.clone(), cx);
        }
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.replace(0..self.text.len(), "", cx);
        self.mark_saved();
    }

    fn is_multiline(&self) -> bool {
        self.role == Role::MultilineTextInput
    }

    fn selection(&self) -> Range<usize> {
        self.anchor.min(self.cursor)..self.anchor.max(self.cursor)
    }

    fn replace(&mut self, range: Range<usize>, new: &str, cx: &mut Context<Self>) {
        self.text.replace_range(range.clone(), new);
        self.cursor = range.start + new.len();
        self.anchor = self.cursor;
        self.composed = None;
        cx.emit(FieldEvent::Changed);
        cx.notify();
    }

    pub fn type_text(&mut self, new: &str, cx: &mut Context<Self>) {
        // The new text keeps its length, which input methods rely on.
        let line_break = if self.is_multiline() { "\n" } else { " " };
        let new = new.replace(['\r', '\n'], line_break);
        self.replace(self.selection(), &new, cx);
    }

    fn place(&self, to: To) -> usize {
        let (before, after) = self.text.split_at(self.cursor);
        match to {
            To::Left => {
                let last = before.grapheme_indices(true).next_back();
                last.map_or(0, |(start, _)| start)
            }
            To::Right => {
                let next = after.graphemes(true).next().unwrap_or_default();
                self.cursor + next.len()
            }
            To::WordLeft => {
                let last = before.unicode_word_indices().next_back();
                last.map_or(0, |(start, _)| start)
            }
            To::WordRight => {
                let next = after.unicode_word_indices().next();
                let end = next.map_or(after.len(), |(start, word)| start + word.len());
                self.cursor + end
            }
            To::Start => before.rfind('\n').map_or(0, |line_break| line_break + 1),
            To::End => self.cursor + after.find('\n').unwrap_or(after.len()),
            To::Up => self.beside(-0.5),
            To::Down => self.beside(1.5),
        }
    }

    /// The place some lines below the top of the cursor.
    fn beside(&self, lines: f32) -> usize {
        let Some(mut position) = self.layout.position_for_index(self.cursor) else {
            return self.cursor;
        };
        position.y += self.layout.line_height() * lines;
        self.at(position)
    }

    fn at(&self, position: Point<Pixels>) -> usize {
        let index = self.layout.index_for_position(position);
        let index = index.unwrap_or_else(|nearest| nearest);
        self.text.floor_char_boundary(index)
    }

    fn select(&mut self, to: usize, cx: &mut Context<Self>) {
        self.cursor = to;
        cx.notify();
    }

    fn go(&mut self, Go(to): &Go, _: &mut Window, cx: &mut Context<Self>) {
        if !self.is_multiline() && [To::Up, To::Down].contains(to) {
            return cx.propagate();
        }
        let selection = self.selection();
        let place = match to {
            To::Left if !selection.is_empty() => selection.start,
            To::Right if !selection.is_empty() => selection.end,
            _ => self.place(*to),
        };
        self.anchor = place;
        self.select(place, cx);
    }

    fn erase(&mut self, Erase(to): &Erase, _: &mut Window, cx: &mut Context<Self>) {
        if self.selection().is_empty() {
            self.cursor = self.place(*to);
        }
        self.replace(self.selection(), "", cx);
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        let selected = &self.text[self.selection()];
        if !selected.is_empty() {
            let item = ClipboardItem::new_string(selected.into());
            cx.write_clipboard(ClipboardKind::Standard, item);
        }
    }

    fn cut(&mut self, _: &Cut, _: &mut Window, cx: &mut Context<Self>) {
        self.copy(cx);
        self.replace(self.selection(), "", cx);
    }

    fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        let item = cx.read_clipboard(ClipboardKind::Standard);
        if let Some(text) = item.and_then(|item| item.text()) {
            self.type_text(&text.replace("\r\n", "\n"), cx);
        }
    }

    fn enter(&mut self, _: &Enter, _: &mut Window, cx: &mut Context<Self>) {
        match self.is_multiline() {
            true => self.type_text("\n", cx),
            false => cx.emit(FieldEvent::Done),
        }
    }

    fn press(&mut self, event: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.select(self.at(event.position), cx);
        if event.click_count == 2 {
            self.anchor = self.place(To::WordLeft);
            self.cursor = self.place(To::WordRight);
        } else if !event.modifiers.shift {
            self.anchor = self.cursor;
        }
    }

    fn drag(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.dragging() && self.focus.is_focused(window) {
            self.select(self.at(event.position), cx);
        }
    }

    /// The same range in UTF-16, which systems count in.
    fn units_of(&self, range: &Range<usize>) -> Range<usize> {
        let count = |end: usize| self.text[..end].encode_utf16().count();
        count(range.start)..count(range.end)
    }

    fn bytes_of(&self, range: &Range<usize>) -> Range<usize> {
        let find = |place: usize| {
            let mut count = 0;
            let before = self.text.chars().take_while(|letter| {
                count += letter.len_utf16();
                count <= place
            });
            before.map(char::len_utf8).sum()
        };
        find(range.start)..find(range.end)
    }

    fn area(&self, range: Range<usize>) -> Option<Bounds<Pixels>> {
        let start = self.layout.position_for_index(range.start)?;
        let end = self.layout.position_for_index(range.end)?;
        let below = point(end.x, end.y + self.layout.line_height());
        Some(Bounds::from_corners(start, below))
    }
}

/// What the system needs for typing, also with input methods.
impl EntityInputHandler for Field {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.bytes_of(&range);
        *adjusted = Some(self.units_of(&range));
        Some(self.text[range].into())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.units_of(&self.selection()),
            reversed: self.cursor < self.anchor,
        })
    }

    fn marked_text_range(
        &self,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.composed.as_ref().map(|range| self.units_of(range))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.composed = None;
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range.map(|range| self.bytes_of(&range));
        if let Some(range) = range.or(self.composed.take()) {
            (self.anchor, self.cursor) = (range.start, range.end);
        }
        self.type_text(text, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace_text_in_range(range, text, window, cx);
        let start = self.cursor - text.len();
        self.composed = (!text.is_empty()).then_some(start..self.cursor);
        if let Some(selected) = selected {
            let before = self.units_of(&(0..start)).end;
            let selected = before + selected.start..before + selected.end;
            let selected = self.bytes_of(&selected);
            (self.anchor, self.cursor) = (selected.start, selected.end);
        }
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        self.area(self.bytes_of(&range))
    }

    fn character_index_for_point(
        &mut self,
        position: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.units_of(&(0..self.at(position))).end)
    }
}

impl Render for Field {
    fn render(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = self.theme.unwrap_or_else(|| Theme::of(window, cx));
        let selected = HighlightStyle {
            background_color: Some(theme.accent.alpha(0.3).into()),
            ..Default::default()
        };
        let underlined = HighlightStyle {
            underline: Some(UnderlineStyle {
                thickness: px(1.0),
                ..Default::default()
            }),
            ..Default::default()
        };
        let highlight = match self.composed.clone() {
            Some(composed) => (composed, underlined),
            None => (self.selection(), selected),
        };
        let shown = match self.text.is_empty() {
            true => SharedString::from(self.hint),
            false => self.text.clone().into(),
        };
        let has_highlight = !self.text.is_empty() && !highlight.0.is_empty();
        let text =
            StyledText::new(shown).with_highlights(has_highlight.then_some(highlight));
        self.layout = text.layout().clone();

        let field = cx.entity();
        let cursor = canvas(
            |_, _, _| (),
            move |bounds, (), window, cx| paint_cursor(&field, bounds, window, cx),
        );
        div()
            .id("field")
            .key_context("Field")
            .role(self.role)
            .aria_label(self.label)
            .aria_value(self.text.clone())
            .track_focus(&self.focus)
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::go))
            .on_action(cx.listener(|field, Select(to): &Select, _, cx| {
                field.select(field.place(*to), cx);
            }))
            .on_action(cx.listener(|field, _: &SelectAll, _, cx| field.select_all(cx)))
            .on_action(cx.listener(Self::erase))
            .on_action(cx.listener(|field, _: &Copy, _, cx| field.copy(cx)))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::enter))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press))
            .on_mouse_move(cx.listener(Self::drag))
            .relative()
            .w_full()
            .px_2()
            .py(px(6.0))
            .rounded_md()
            .border_2()
            .border_color(gpui::transparent_black())
            .line_height(px(20.0))
            .text_color(theme.text)
            .when(self.role == Role::SearchInput, |field| {
                field.pl_8().bg(theme.side).child(
                    div()
                        .absolute()
                        .left_2()
                        .top_2()
                        .child(icon(icon!("search"), theme.muted).size(px(16.0))),
                )
            })
            .when(self.text.is_empty(), |it| it.text_color(theme.muted))
            .hover(|field| field.bg(theme.field))
            .focus(|field| field.bg(theme.field).border_color(theme.accent))
            .child(text)
            .child(cursor.absolute().size_full())
    }
}

fn paint_cursor(
    field: &Entity<Field>,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let focus = field.read(cx).focus.clone();
    let handler = ElementInputHandler::new(bounds, field.clone());
    window.handle_input(&focus, handler, cx);

    let cursor = field.read(cx).cursor;
    if focus.is_focused(window)
        && let Some(area) = field.read(cx).area(cursor..cursor)
    {
        let line = Bounds::new(area.origin, size(px(1.5), area.size.height));
        let theme = field.read(cx).theme;
        let theme = theme.unwrap_or_else(|| Theme::of(window, cx));
        window.paint_quad(fill(line, theme.text));
    }
}
