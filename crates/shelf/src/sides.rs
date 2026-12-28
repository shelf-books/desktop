// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

//! The left and right side of the window, whose edges can be dragged.

use crate::{library_view::LibraryView, texts::TEXTS, theme::Theme};
use gpui::{
    Context, Div, DragMoveEvent, Empty, Stateful, Window, actions, div, prelude::*, px,
};
use serde::{Deserialize, Serialize};
use std::ops::RangeInclusive;

actions!(shelf, [ToggleLeft]);

const LEFT: RangeInclusive<f32> = 180.0..=400.0;
const RIGHT: RangeInclusive<f32> = 260.0..=640.0;
/// A side that is dragged to less than this part of its smallest width closes.
const CLOSES: f32 = 0.6;
const MIDDLE: f32 = 340.0;
const EDGE: f32 = 8.0;

/// How the user left them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sides {
    left: f32,
    right: f32,
    is_left_closed: bool,
}

impl Default for Sides {
    fn default() -> Self {
        Self {
            left: 220.0,
            right: 320.0,
            is_left_closed: false,
        }
    }
}

/// What is dragged: the edge of this side.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Side {
    Left,
    Right,
}

impl LibraryView {
    /// How wide both are now. The middle keeps some room in a small window.
    pub fn side_widths(&self, window: &Window) -> (f32, f32) {
        let sides = &self.settings.saved.sides;
        let left = match sides.is_left_closed {
            true => 0.0,
            false => sides.left.clamp(*LEFT.start(), *LEFT.end()),
        };
        let has_right = self.details.is_some() || self.several.is_some();
        let is_whole =
            self.is_book_open || self.compared.is_some() || self.visit.is_statistics();
        if !has_right || self.settings.is_open || is_whole {
            return (left, 0.0);
        }
        let room = f32::from(window.viewport_size().width) - left - MIDDLE;
        let widest = room.clamp(*RIGHT.start(), *RIGHT.end());
        (left, sides.right.clamp(*RIGHT.start(), widest))
    }

    pub fn middle_width(&self, window: &Window) -> f32 {
        let (left, right) = self.side_widths(window);
        f32::from(window.viewport_size().width) - left - right
    }

    /// Lies over the whole window, so the edges are above both sides.
    pub fn with_edges(
        &self,
        area: Div,
        theme: Theme,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let (left, right) = self.side_widths(window);
        let edge = |side: Side, id: &'static str| {
            div()
                .id(id)
                .absolute()
                .top_0()
                .h_full()
                .w(px(EDGE))
                .cursor_col_resize()
                .hover(|edge| edge.bg(theme.accent.alpha(0.2)))
                .on_drag(side, |_, _, _, cx| cx.new(|_| Empty))
        };
        let left_edge = edge(Side::Left, "left edge").left(px(left - EDGE / 2.0));
        let right_edge = edge(Side::Right, "right edge").right(px(right - EDGE / 2.0));
        area.relative()
            .when(left > 0.0, |area| area.child(left_edge))
            .when(right > 0.0, |area| area.child(right_edge))
            .on_drag_move(cx.listener(Self::drag_edge))
            .on_drop(cx.listener(|view, _: &Side, window, cx| {
                view.change_settings(|_| (), window, cx, |_, _, _| ());
            }))
    }

    fn drag_edge(
        &mut self,
        event: &DragMoveEvent<Side>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let place = f32::from(event.event.position.x);
        match *event.drag(cx) {
            Side::Left => {
                let is_closed = place < CLOSES * LEFT.start();
                self.settings.saved.sides.is_left_closed = is_closed;
                if is_closed {
                    self.leave_left(window, cx);
                } else {
                    self.settings.saved.sides.left = place;
                }
            }
            Side::Right if !self.is_book_open => {
                let width = f32::from(window.viewport_size().width) - place;
                if width < CLOSES * RIGHT.start() {
                    return self.close_details(window, cx);
                }
                self.settings.saved.sides.right = width;
            }
            Side::Right => {}
        }
        cx.notify();
    }

    /// Or else the keyboard would do nothing.
    fn leave_left(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.left.contains_focused(window, cx) {
            let middle = match self.settings.is_open {
                true => &self.settings.focus,
                false => &self.books,
            };
            window.focus(middle, cx);
        }
    }

    pub fn toggle_left(
        &mut self,
        _: &ToggleLeft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.leave_left(window, cx);
        let toggle = |settings: &mut crate::settings::Settings| {
            settings.sides.is_left_closed ^= true;
        };
        self.change_settings(toggle, window, cx, |_, _, _| ());
    }

    /// Always before the heading, so it is in the same place for both.
    pub fn left_button(&self, theme: Theme, cx: &Context<Self>) -> Stateful<Div> {
        let is_open = !self.settings.saved.sides.is_left_closed;
        let label = match is_open {
            true => TEXTS.close_sidebar,
            false => TEXTS.open_sidebar,
        };
        theme
            .icon_button("toggle left", label, icon!("panel-left"), false)
            .aria_expanded(is_open)
            .ml(px(-10.0))
            .mr_1()
            .on_click(cx.listener(|view, _, window, cx| {
                view.toggle_left(&ToggleLeft, window, cx);
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        folders::Folders,
        library_view::tests::{open, wait},
        settings::Settings,
    };
    use gpui::{Modifiers, MouseButton, TestAppContext, VisualTestContext, point};

    fn drag(from: f32, to: f32, cx: &mut VisualTestContext) {
        let place = |x: f32| point(px(x), px(300.0));
        let (left, none) = (MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(place(from), None, none);
        cx.simulate_mouse_down(place(from), left, none);
        for step in [0.5, 1.0] {
            let x = from + (to - from) * step;
            cx.simulate_mouse_move(place(x), left, none);
        }
        cx.simulate_mouse_up(place(to), left, none);
    }

    #[gpui::test]
    fn drags_closes_and_remembers_both_sides(cx: &mut TestAppContext) {
        let (folder, view, mut cx) = open(["Momo", "Emma"], cx);
        let cx = &mut cx;
        cx.simulate_keystrokes("down");
        wait(&view, cx, |view| view.details.is_some());
        let widths = |cx: &mut VisualTestContext| {
            view.update_in(cx, |view, window, _| view.side_widths(window))
        };
        let end = cx.update(|window, _| f32::from(window.viewport_size().width));
        assert_eq!(widths(cx), (220.0, 320.0));

        drag(220.0, 300.0, cx);
        drag(end - 320.0, end - 400.0, cx);
        assert_eq!(widths(cx), (300.0, 400.0));
        drag(300.0, 20.0, cx);
        drag(end - 400.0, end - 20.0, cx);
        assert_eq!(widths(cx), (0.0, 0.0));
        assert!(view.read_with(cx, |view, _| view.details.is_none()));

        cx.simulate_keystrokes(secondary!("b"));
        cx.simulate_keystrokes("down");
        wait(&view, cx, |view| view.details.is_some());
        assert_eq!(widths(cx), (300.0, 400.0));
        let file = Folders::inside(folder.path()).settings();
        wait(&view, cx, |_| {
            let sides = Settings::read(&file).sides;
            (sides.left, sides.right, sides.is_left_closed) == (300.0, 400.0, false)
        });
    }
}
