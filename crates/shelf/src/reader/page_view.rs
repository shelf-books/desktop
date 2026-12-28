// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

//! The pages of PDFs and comics: drawn in the background in the size they are shown,
//! enlarged and moved around.

use super::*;
use gpui::{ContentMask, RenderImage};

const DRAWN_AT_ONCE: usize = 2;
const MOST_ZOOM: f32 = 4.0;
pub const KEY_STEP: f32 = 80.0;

pub struct PageView {
    pub zoom: f32,
    /// How far enlarged pages are moved. Can be too far, see `limited`.
    offset: Point<Pixels>,
    pub grabbed: Option<Point<Pixels>>,
    /// The pages in view and those beside them, each with the size it had to fit into.
    pictures: HashMap<usize, (Size<f32>, Picture)>,
    drawing: Vec<usize>,
}

impl Default for PageView {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            offset: Point::default(),
            grabbed: None,
            pictures: HashMap::new(),
            drawing: Vec::new(),
        }
    }
}

impl PageView {
    pub fn is_enlarged(&self) -> bool {
        self.zoom > 1.0
    }

    pub fn is_broken(&self, page: usize) -> bool {
        matches!(self.pictures.get(&page), Some((_, Picture::Missing)))
    }

    #[cfg(test)]
    pub fn drawn(&self) -> Vec<usize> {
        self.pictures.keys().copied().collect()
    }

    pub fn take_pictures(&mut self) -> impl Iterator<Item = Picture> {
        self.pictures.drain().map(|(_, (_, picture))| picture)
    }
}

/// Draws a page as large as it fits into an area, both in pixels of the screen.
fn drawn(book: &Book, page: usize, area: Size<f32>) -> Result<Arc<RenderImage>> {
    let formats::Content::Pages(pages) = &book.content else {
        unreachable!("text is drawn line by line")
    };
    let (width, height) = pages.size(page)?;
    let scale = (area.width / width)
        .min(area.height / height)
        .min((covers::MOST_PIXELS / (width * height)).sqrt());
    let picture = pages.render(page, (width * scale).max(1.0) as u32)?;
    Ok(covers::rendered(picture.into()))
}

impl Reader {
    /// Draws the pages in view and prepares the next and previous ones, so turning the
    /// page never waits. Forgets all others.
    pub(super) fn load_pages(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if text_of(&self.typesetter.book).is_some() {
            return;
        }
        let view = self.pages_in_view();
        let next = view.end..self.pages.beside(view.end).end;
        let previous = view
            .start
            .checked_sub(1)
            .map(|page| self.pages.beside(page));
        let size = |zoom: f32| {
            let scale = zoom * window.scale_factor();
            self.pages.style.page.map(|side| f32::from(side) * scale)
        };
        let beside = next.chain(previous.into_iter().flatten());
        let beside = beside.map(|page| (page, size(1.0)));
        let wanted = view.map(|page| (page, size(self.page_view.zoom)));
        let wanted: Vec<_> = wanted.chain(beside).collect();

        let PageView {
            pictures, drawing, ..
        } = &mut self.page_view;
        let is_far = |page: &usize, _: &mut _| !wanted.iter().any(|(it, _)| it == page);
        for (_, (_, picture)) in pictures.extract_if(is_far) {
            if let Picture::Ready(picture) = picture {
                cx.drop_image(picture, Some(window));
            }
        }

        let is_missing = |(page, size): &(usize, Size<f32>)| match pictures.get(page) {
            _ if drawing.contains(page) => false,
            Some((_, Picture::Missing)) => false,
            Some((known, _)) => known != size,
            None => true,
        };
        let free = DRAWN_AT_ONCE.saturating_sub(drawing.len());
        let missing: Vec<_> = wanted.into_iter().filter(is_missing).take(free).collect();
        for (page, size) in missing {
            drawing.push(page);
            let book = self.typesetter.book.clone();
            cx.spawn(async move |reader, cx| {
                let draw = async move { drawn(&book, page, size) };
                let picture = cx.background_spawn(draw).await;
                let picture = picture.map_or(Picture::Missing, Picture::Ready);
                let keep = |reader: &mut Self, cx: &mut Context<Self>| {
                    let view = &mut reader.page_view;
                    view.drawing.retain(|it| *it != page);
                    let old = view.pictures.insert(page, (size, picture));
                    if let Some((_, Picture::Ready(old))) = old {
                        cx.drop_image(old, None);
                    }
                    cx.notify();
                };
                reader.update(cx, keep).ok();
            })
            .detach();
        }
    }

    /// The part of the window for pages.
    pub(super) fn view(&self, window: &Window) -> Bounds<Pixels> {
        if self.enlarged.is_some() {
            return Self::enlarged_view(window);
        }
        let PageStyle { page, top, .. } = self.pages.style;
        let left = self.panel_width();
        let size = size(window.viewport_size().width - left, page.height);
        Bounds::new(point(left, top), size)
    }

    /// Where a page is while it is not moved.
    fn resting_area(&self, page: usize, window: &Window) -> Bounds<Pixels> {
        let PageStyle {
            page: free,
            top,
            shape,
            ..
        } = self.pages.style;
        let picture = match self.page_view.pictures.get(&page) {
            Some((_, Picture::Ready(picture))) => Some(picture.size(0)),
            _ => None,
        };
        let natural = picture.map_or(size(shape.unwrap_or(1.0), 1.0), |size| {
            size.map(|side| i32::from(side) as f32)
        });
        let scale = (free.width / natural.width).min(free.height / natural.height);
        let fitting = natural.map(|side| scale * side);

        // Pages beside each other touch in the middle.
        let view = self.pages_in_view();
        let is_first = page == view.start;
        let share = match view.len() {
            1 => 0.5,
            _ if is_first == is_right_to_left(&self.typesetter.book) => 0.0,
            _ => 1.0,
        };
        let origin = point(
            self.page_left(page, window) + (free.width - fitting.width) * share,
            top + (free.height - fitting.height) / 2.0,
        );

        let (zoom, middle) = (self.page_view.zoom, self.view(window).center());
        let mut size = fitting.map(|side| side * zoom);
        // Else a picture that is a fraction of a pixel smaller would be blurred.
        let exact = natural.map(|side| px(side / window.scale_factor()));
        if (exact.width - size.width).abs() < px(2.0) {
            size = exact;
        }
        Bounds::new(middle + (origin - middle) * zoom, size)
    }

    /// Enlarged pages can be moved until their edge is in view.
    fn limited(&self, offset: Point<Pixels>, window: &Window) -> Point<Pixels> {
        let view = self.view(window);
        let areas = self.pages_in_view();
        let areas = areas.map(|page| self.resting_area(page, window));
        let all = match self.enlarged {
            Some(_) => self.enlarged_area(window),
            None => areas.reduce(|one, other| one.union(&other)),
        };
        let Some(all) = all else {
            return offset;
        };
        let limit = |offset: Pixels, least: Pixels, most: Pixels| match least < most {
            true => offset.clamp(least, most),
            false => px(0.0),
        };
        point(
            limit(
                offset.x,
                view.right() - all.right(),
                view.left() - all.left(),
            ),
            limit(
                offset.y,
                view.bottom() - all.bottom(),
                view.top() - all.top(),
            ),
        )
    }

    pub(super) fn offset(&self, window: &Window) -> Point<Pixels> {
        self.limited(self.page_view.offset, window)
    }

    fn page_area(&self, page: usize, window: &Window) -> Bounds<Pixels> {
        self.resting_area(page, window) + self.offset(window)
    }

    pub(super) fn draw_page(&self, page: usize, window: &mut Window) {
        let area = self.page_area(page, window);
        let bounds = self.view(window);
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            let Some((_, Picture::Ready(picture))) = self.page_view.pictures.get(&page)
            else {
                return window.paint_quad(fill(area, self.theme().side));
            };
            // Some pictures of comics are transparent.
            window.paint_quad(fill(area, rgb(0xffffff)));
            let corners = px(0.0).into();
            window
                .paint_image(area, area, corners, picture.clone(), 0, false)
                .ok();
        });
    }

    /// What is said in place of pages that cannot be drawn.
    pub(super) fn broken_pages(&self, window: &Window) -> Vec<Div> {
        let pages = self.pages_in_view();
        let pages = pages.filter(|page| self.page_view.is_broken(*page));
        let message = |page| {
            let area = self.page_area(page, window);
            div()
                .absolute()
                .left(area.left())
                .top(area.top())
                .w(area.size.width)
                .h(area.size.height)
                .p_4()
                .flex()
                .items_center()
                .justify_center()
                .text_center()
                .text_color(self.theme().muted)
                .child(TEXTS.broken_page)
        };
        pages.map(message).collect()
    }

    /// Changes how large pages are. What is at the point `at` stays there.
    pub(super) fn zoom(
        &mut self,
        factor: f32,
        at: Point<Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let from_middle = at - self.view(window).center();
        let offset = self.offset(window);
        let zoom = (self.page_view.zoom * factor).clamp(1.0, MOST_ZOOM);
        let factor = zoom / self.page_view.zoom;
        self.page_view.zoom = zoom;
        let offset = from_middle - (from_middle - offset) * factor;
        self.page_view.offset = self.limited(offset, window);
        cx.notify();
    }

    pub(super) fn zoom_by_wheel(
        &mut self,
        event: &ScrollEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let delta = event.delta.pixel_delta(px(20.0), window.viewport_size());
        let factor = (f32::from(delta.y) / WHEEL_PER_ZOOM).exp();
        self.zoom(factor, event.position, window, cx);
    }

    pub(super) fn show_whole_page(&mut self, cx: &mut Context<Self>) {
        self.page_view.zoom = 1.0;
        cx.notify();
    }

    /// Moves enlarged pages and returns whether they were not at the edge yet.
    pub(super) fn move_by(
        &mut self,
        distance: Point<Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.page_view.is_enlarged() {
            return false;
        }
        let before = self.offset(window);
        self.page_view.offset = self.limited(before + distance, window);
        cx.notify();
        self.page_view.offset != before
    }

    pub(super) fn move_by_key(
        &mut self,
        key: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let distance = match key {
            "left" => point(KEY_STEP, 0.0),
            "right" => point(-KEY_STEP, 0.0),
            "up" => point(0.0, KEY_STEP),
            _ => point(0.0, -KEY_STEP),
        };
        self.move_by(distance.map(px), window, cx)
    }

    pub(super) fn drag(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !event.dragging() {
            self.page_view.grabbed = None;
            return;
        }
        let Some(last) = self.page_view.grabbed.or(self.pressed) else {
            return;
        };
        let distance = event.position - last;
        let is_click = distance.x.abs() + distance.y.abs() <= px(5.0);
        if self.page_view.grabbed.is_none() && is_click {
            return;
        }
        self.pressed = None;
        self.page_view.grabbed = Some(event.position);
        self.move_by(distance, window, cx);
    }

    /// Turning forward shows the start of enlarged pages, turning back their end.
    pub(super) fn show_edge(&mut self, is_start: bool) {
        let far = px(1e6);
        let is_left = is_start != is_right_to_left(&self.typesetter.book);
        self.page_view.offset = point(
            if is_left { far } else { -far },
            if is_start { far } else { -far },
        );
    }
}
