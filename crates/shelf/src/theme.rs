// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use gpui::{
    App, BoxShadow, Context, Div, ElementId, Image, ImageFormat, Rgba, Role,
    SharedString, Stateful, Svg, Window, WindowAppearance, black, div, prelude::*, px,
    rgb, svg,
};
use std::{
    borrow::Cow,
    sync::{Arc, LazyLock},
};

pub const FONT: &str = "Figtree";
/// For the titles of shelves and books.
pub const SERIF: &str = "Fraunces 72pt";
pub const GAP: f32 = 24.0;

static CARDS: LazyLock<[Arc<Image>; 2]> = LazyLock::new(|| {
    let light = include_bytes!("../assets/cards_light.webp").to_vec();
    let dark = include_bytes!("../assets/cards_dark.webp").to_vec();
    [light, dark].map(|bytes| Arc::new(Image::from_bytes(ImageFormat::WEBP, bytes)))
});

#[derive(Clone, Copy)]
pub struct Theme {
    pub page: Rgba,
    pub side: Rgba,
    pub field: Rgba,
    pub text: Rgba,
    pub muted: Rgba,
    pub accent: Rgba,
    pub on_accent: Rgba,
    pub is_dark: bool,
}

impl Theme {
    pub fn of(window: &Window) -> Theme {
        use WindowAppearance::{Dark, VibrantDark};
        let is_dark = matches!(window.appearance(), Dark | VibrantDark);
        let [page, side, field, text, muted, accent, on_accent] = match is_dark {
            false => [
                0xf8f4eb, 0xefe8da, 0xe7decd, 0x2b2420, 0x665a50, 0x1f3a2e, 0xfff8ee,
            ],
            true => [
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
            is_dark,
        }
    }

    /// The picture of the empty library.
    pub fn cards(self) -> Arc<Image> {
        CARDS[usize::from(self.is_dark)].clone()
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
            .tooltip(move |_, cx| cx.new(|_| Tooltip(label.clone())).into())
    }

    /// The most important button, of which there is only one.
    pub fn main_button(
        self,
        id: impl Into<ElementId>,
        label: &'static str,
    ) -> Stateful<Div> {
        self.pressable(id, label)
            .px_4()
            .bg(self.accent)
            .text_color(self.on_accent)
            .hover(move |button| button.bg(self.accent.alpha(0.9)))
            .focus_visible(move |button| button.border_color(self.text))
            .child(label)
    }
}

struct Tooltip(SharedString);

impl Render for Tooltip {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(window);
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
