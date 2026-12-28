// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use gpui::{
    App, BoxShadow, Context, Div, ElementId, Global, Rgba, Role, SharedString, Stateful,
    Svg, TextSystem, Window, WindowAppearance, black, div, prelude::*, px, rgb, svg,
};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;

pub const FONT: &str = "Figtree";
/// For the titles of shelves and books.
pub const SERIF: &str = "Fraunces 72pt";
pub const GAP: f32 = 24.0;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Colors {
    Light,
    /// Only for pages of books.
    Sepia,
    Dark,
}

#[derive(Clone, Copy, PartialEq)]
pub struct Theme {
    pub page: Rgba,
    pub side: Rgba,
    pub field: Rgba,
    pub text: Rgba,
    pub muted: Rgba,
    pub accent: Rgba,
    pub on_accent: Rgba,
}

impl Colors {
    pub fn theme(self) -> Theme {
        let [page, side, field, text, muted, accent, on_accent] = match self {
            Colors::Light => [
                0xf8f4eb, 0xefe8da, 0xe7decd, 0x2b2420, 0x665a50, 0x1f3a2e, 0xfff8ee,
            ],
            Colors::Sepia => [
                0xf0e2c6, 0xe6d5b4, 0xdac69f, 0x43321f, 0x6b553a, 0x7a3b1d, 0xfff8ee,
            ],
            Colors::Dark => [
                0x141011, 0x1c1718, 0x2a2324, 0xefe6dc, 0xb9adaa, 0xf0a85a, 0x24160a,
            ],
        }
        .map(rgb);
        Theme {
            page,
            side,
            field,
            text,
            muted,
            accent,
            on_accent,
        }
    }
}

/// What the user chose for the window. None follows the system.
struct Chosen(Option<Colors>);

impl Global for Chosen {}

/// Also for the frame of the window, where the system allows it.
pub fn choose_colors(colors: Option<Colors>, cx: &mut App) {
    cx.set_window_appearance(colors.map(|colors| match colors {
        Colors::Dark => WindowAppearance::Dark,
        Colors::Light | Colors::Sepia => WindowAppearance::Light,
    }));
    cx.set_global(Chosen(colors));
    cx.refresh_windows();
}

impl Theme {
    pub fn of(window: &Window, cx: &App) -> Theme {
        use WindowAppearance::{Dark, VibrantDark};
        if let Some(Chosen(Some(colors))) = cx.try_global() {
            return colors.theme();
        }
        match window.appearance() {
            Dark | VibrantDark => Colors::Dark.theme(),
            _ => Colors::Light.theme(),
        }
    }

    pub fn hairline(self) -> Rgba {
        self.text.alpha(0.1)
    }

    /// Something to press, by mouse or keyboard.
    pub fn button(
        self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        is_chosen: bool,
    ) -> Stateful<Div> {
        let color = self.field.alpha(if is_chosen { 1.0 } else { 0.0 });
        self.pressable(id, label)
            .aria_selected(is_chosen)
            .bg(color)
            .hover(move |button| button.bg(self.field))
            .focus_visible(move |button| button.border_color(self.accent))
    }

    fn pressable(
        self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .role(Role::Button)
            .aria_label(label)
            .focusable()
            .tab_stop(true)
            .h(px(36.0))
            .px_2()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .rounded_md()
            .border_2()
            .border_color(gpui::transparent_black())
            .cursor_pointer()
    }

    pub fn icon_button(
        self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        picture: &[u8],
        is_chosen: bool,
    ) -> Stateful<Div> {
        let label = label.into();
        let color = if is_chosen { self.text } else { self.muted };
        self.button(id, label.clone(), is_chosen)
            .child(icon(picture, color))
            .tooltip(move |_, cx| cx.new(|_| Tooltip(label.clone(), self)).into())
    }

    /// The most important button, of which there is only one.
    pub fn main_button(
        self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
    ) -> Stateful<Div> {
        let label = label.into();
        self.pressable(id, label.clone())
            .px_4()
            .bg(self.accent)
            .text_color(self.on_accent)
            .hover(move |button| button.bg(self.accent.alpha(0.9)))
            .focus_visible(move |button| button.border_color(self.text))
            .child(label)
    }
}

pub struct Tooltip(pub SharedString, pub Theme);

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let theme = self.1;
        div()
            .px_2()
            .py_1()
            .rounded_md()
            .font_family(FONT)
            .text_xs()
            .bg(theme.text)
            .text_color(theme.page)
            .child(self.0.clone())
    }
}

pub fn icon(picture: &[u8], color: Rgba) -> Svg {
    svg()
        .data(picture)
        .size(px(20.0))
        .flex_none()
        .text_color(color)
}

/// The soft shadow of something that lies `height` pixels above the page.
pub fn shadow(height: f32) -> Vec<BoxShadow> {
    let near = BoxShadow::new(px(0.0), px(1.0), black().opacity(0.14));
    let far = BoxShadow::new(px(0.0), px(height), black().opacity(0.14));
    vec![near.blur_radius(px(2.0)), far.blur_radius(px(2.5 * height))]
}

pub fn load_fonts(cx: &App) {
    let regular = include_bytes!("../assets/Figtree-Regular.ttf").as_slice();
    let semibold = include_bytes!("../assets/Figtree-SemiBold.ttf").as_slice();
    let serif = include_bytes!("../assets/Fraunces72pt-Regular.ttf").as_slice();
    let fonts = [regular, semibold, serif].map(Cow::Borrowed).to_vec();
    cx.text_system()
        .add_fonts(fonts)
        .expect("our own fonts are valid");
}

/// Those only books need, so the app starts without them.
pub fn load_book_fonts(text_system: &TextSystem) {
    let fonts = [
        include_bytes!("../assets/Literata-Regular.ttf").as_slice(),
        include_bytes!("../assets/Literata-Italic.ttf"),
        include_bytes!("../assets/Literata-Bold.ttf"),
        include_bytes!("../assets/Literata-BoldItalic.ttf"),
        include_bytes!("../assets/Figtree-Italic.ttf"),
        include_bytes!("../assets/Figtree-SemiBoldItalic.ttf"),
        include_bytes!("../assets/AtkinsonHyperlegible-Regular.ttf"),
        include_bytes!("../assets/AtkinsonHyperlegible-Italic.ttf"),
        include_bytes!("../assets/AtkinsonHyperlegible-Bold.ttf"),
        include_bytes!("../assets/AtkinsonHyperlegible-BoldItalic.ttf"),
    ];
    text_system
        .add_fonts(fonts.map(Cow::Borrowed).to_vec())
        .expect("our own fonts are valid");
}
