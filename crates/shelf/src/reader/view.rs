// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

//! How an open book looks: pages, buttons, lists and menus.

use super::*;

impl Reader {
    fn draw(&self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        for page in self.pages_in_view() {
            let top = self.pages.style.top;
            let origin = bounds.origin + point(self.page_left(page, window), top);
            for piece in &self.pages.pages[page] {
                self.draw_marks(piece, origin, window);
                self.draw_piece(piece, origin, window, cx);
            }
        }
    }

    fn draw_marks(&self, piece: &Piece, origin: Point<Pixels>, window: &mut Window) {
        let theme = self.theme();
        let marks = self.marks_in_view().map(|mark| {
            let color = rgb(MARK_COLORS[mark.color].1).alpha(0.4);
            (mark.start()..mark.end, color, !mark.note.is_empty())
        });
        let selected = self
            .selection
            .iter()
            .filter(|selection| selection.mark.is_none())
            .map(|selection| (selection.range(), theme.accent.alpha(0.22), false));
        let hit = self.hit.iter();
        let hit = hit.filter(|(section, _)| *section == self.pages.section.number);
        let hit = hit.map(|(_, range)| (range.clone(), theme.accent.alpha(0.22), false));
        for (range, color, has_note) in marks.chain(selected).chain(hit) {
            let part = part_of(&range, piece.block, piece.range.clone());
            if part.is_empty() {
                continue;
            }
            // Lower than the line, so lines stay apart.
            let height = piece.bounds.size.height * 0.84;
            let top = piece.bounds.top() + piece.bounds.size.height * 0.08;
            for area in piece.boxes(&part) {
                let area = Bounds::new(
                    origin + point(area.start - px(1.0), top),
                    size(area.end - area.start + px(2.0), height),
                );
                window.paint_quad(fill(area, color).corner_radii(px(2.0)));
                let is_end = range.end == (piece.block, part.end);
                if has_note && is_end {
                    let dot = area.top_right() - point(px(2.0), px(3.0));
                    let dot = Bounds::new(dot, size(px(6.0), px(6.0)));
                    window.paint_quad(fill(dot, theme.accent).corner_radii(px(3.0)));
                }
            }
        }
    }

    pub(super) fn draw_piece(
        &self,
        piece: &Piece,
        origin: Point<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let theme = self.theme();
        let area = piece.bounds + origin;
        match &piece.content {
            Content::Text { line, top, .. } | Content::Ruby { line, top } => {
                let start = area.origin + point(px(0.0), *top);
                let height = area.size.height;
                line.paint(start, height, TextAlign::Left, None, window, cx)
                    .ok();
            }
            Content::Page => self.draw_page(piece.block, window),
            Content::Rule => window.paint_quad(fill(area, theme.muted.alpha(0.5))),
            Content::Picture(path) => {
                let Some((_, Picture::Ready(picture))) = self.pictures.get(path) else {
                    return window.paint_quad(fill(area, theme.side));
                };
                // Many drawings are black on nothing.
                if theme == Colors::Dark.theme() {
                    window.paint_quad(fill(area, Colors::Light.theme().page));
                }
                let corners = px(0.0).into();
                window
                    .paint_image(area, area, corners, picture.clone(), 0, false)
                    .ok();
            }
        }
    }

    fn pages(&self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let pages = self.pages_in_view();
        let spots = self.pages.spots(&pages);
        let chapter = self.chapter(spots.start).unwrap_or(&self.title).to_owned();
        let value = match text_of(&self.typesetter.book) {
            Some(_) => self.pages.text(&spots),
            None => format!("{} {}", TEXTS.page, self.progress()),
        };
        let is_on_link = self
            .spot_at(window.mouse_position(), window)
            .is_some_and(|(spot, is_on)| is_on && self.pages.link_at(spot).is_some());
        let buttons = self.enlarge_buttons(self.shows_controls(window), window, cx);
        let reader = cx.entity();
        let drawn = canvas(
            |_, _, _| (),
            move |bounds, (), window, cx| {
                reader.update(cx, |reader, cx| reader.draw(bounds, window, cx));
            },
        );
        div()
            .id("pages")
            .key_context("Pages")
            .role(Role::Document)
            .aria_label(chapter)
            .aria_value(value)
            .track_focus(&self.focus)
            .absolute()
            .size_full()
            .when(is_on_link, |pages| pages.cursor(CursorStyle::PointingHand))
            .when(self.page_view.is_enlarged(), |pages| {
                pages.cursor(CursorStyle::OpenHand)
            })
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_move(cx.listener(Self::mouse_moved))
            .on_scroll(cx.listener(Self::wheel))
            .child(drawn.size_full())
            .children(self.broken_pages(window))
            .children(buttons)
    }

    fn shows_controls(&self, window: &Window) -> bool {
        self.are_controls_shown
            || self.panel.is_some()
            || self.is_look_open
            || !(self.focus.is_focused(window) || self.above.is_focused(window))
    }

    /// Behind buttons that lie on a page.
    fn cover(&self, is_shown: bool, area: Div) -> Div {
        let is_on_page = is_shown && self.pages.style.top < px(HEAD);
        area.when(is_on_page, |it| it.bg(self.theme().page.alpha(0.92)))
    }

    fn controls(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = self.theme();
        let is_shown = self.shows_controls(window);
        let is_marked = self.bookmark().is_some();
        let bookmark = match is_marked {
            true => icon!("bookmark-filled"),
            false => icon!("bookmark"),
        };
        let is_open = |panel| self.panel == Some(panel);
        let panels = [
            (
                Panel::Contents,
                TEXTS.contents,
                icon!("table-of-contents"),
                "t",
            ),
            (Panel::Marks, TEXTS.marks, icon!("highlighter"), "m"),
            (Panel::Search, TEXTS.search, icon!("search"), "f"),
        ];
        let panels = panels.into_iter().filter(|(panel, ..)| self.has(*panel));
        let panels = panels.map(|(panel, label, picture, key)| {
            theme
                .icon_button(label, label, picture, is_open(panel))
                .aria_expanded(is_open(panel))
                .aria_keyshortcuts(format!("Control+{key}"))
                .on_click(cx.listener(move |reader, _, window, cx| {
                    reader.open_panel(Some(panel), window, cx);
                }))
        });
        let (label, picture) = match text_of(&self.typesetter.book) {
            Some(_) => (TEXTS.look, icon!("a-large-small")),
            None => (TEXTS.page_colors, icon!("palette")),
        };
        let look = theme
            .icon_button("look", label, picture, self.is_look_open)
            .aria_expanded(self.is_look_open)
            .on_click(cx.listener(|reader, _, window, cx| {
                reader.is_look_open ^= true;
                window.focus(&reader.focus, cx);
                cx.notify();
            }));
        let label = if is_marked {
            TEXTS.remove_bookmark
        } else {
            TEXTS.add_bookmark
        };
        let bookmark = theme
            .icon_button("bookmark", label, bookmark, is_marked)
            .aria_keyshortcuts("Control+d")
            .on_click(cx.listener(|reader, _, window, cx| {
                reader.toggle_bookmark(&Bookmark, window, cx);
            }));
        let close = theme
            .icon_button("close book", TEXTS.close_book, icon!("arrow-left"), false)
            .aria_keyshortcuts("Escape")
            .on_click(cx.listener(|reader, _, window, cx| reader.close(window, cx)));
        let (label, picture) = match window.is_fullscreen() {
            true => (TEXTS.leave_full_screen, icon!("minimize-2")),
            false => (TEXTS.full_screen, icon!("maximize-2")),
        };
        let full_screen = theme
            // With another id, the old label under the mouse goes away.
            .icon_button(label, label, picture, false)
            .aria_keyshortcuts("F11")
            .on_click(cx.listener(|reader, _, window, cx| {
                window.focus(&reader.focus, cx);
                reader.toggle_full_screen(&FullScreen, window, cx);
            }));
        let hidden = |it: Div| it.when(!is_shown, |it| it.opacity(0.0));
        // A click on a button must not turn the page below it.
        let buttons =
            || div().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        self.cover(is_shown, div())
            .absolute()
            .top_0()
            .right_0()
            .left(self.panel_width())
            .h(px(HEAD))
            .px_3()
            .flex()
            .items_center()
            .child(div().flex().flex_1().child(hidden(buttons()).child(close)))
            .child(hidden(
                div()
                    .min_w_0()
                    .font_family(SERIF)
                    .text_color(theme.muted)
                    .truncate()
                    .child(self.title.clone()),
            ))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .justify_end()
                    .gap_1()
                    .child(
                        hidden(buttons())
                            .flex()
                            .gap_1()
                            .children(panels)
                            .child(look)
                            .child(full_screen),
                    )
                    // Stays in view where there is a bookmark.
                    .child(
                        buttons()
                            .when(!is_shown && !is_marked, |it| it.opacity(0.0))
                            .child(bookmark),
                    ),
            )
    }

    fn foot(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = self.theme();
        let is_shown = !window.is_fullscreen() || self.shows_controls(window);
        let chapter = self.chapter(self.pages.start_of(self.page));
        let back = (!self.came_from.is_empty()).then(|| {
            theme
                .button("back", TEXTS.back, false)
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .aria_keyshortcuts("Alt+Left")
                .on_click(cx.listener(|reader, _, window, cx| {
                    window.focus(&reader.focus, cx);
                    reader.go_back(&GoBack, window, cx);
                }))
                .child(icon(icon!("undo-2"), theme.muted).size(px(16.0)))
                .child(TEXTS.back)
        });
        let stay = self.reading_place.is_some().then(|| {
            theme
                .button("stay", TEXTS.stay_here, false)
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(|reader, _, window, cx| {
                    window.focus(&reader.focus, cx);
                    reader.stay(cx);
                }))
                .child(TEXTS.stay_here)
        });
        let in_chapter = self.time_left_in_chapter();
        let in_chapter = in_chapter.map(|time| format!("{time} {}", TEXTS.in_chapter));
        let left = div()
            .flex_1()
            .min_w_0()
            .flex()
            .gap_3()
            .children(chapter.map(|it| div().min_w_0().truncate().child(it.to_owned())))
            .children(in_chapter.map(|time| div().flex_none().child(time)));
        let place = [self.place_text(), self.time_left()];
        let place = place.into_iter().flatten().collect::<Vec<_>>().join(" · ");
        let place = theme
            .button("place", place.clone(), self.is_asking_for_page)
            .aria_description(TEXTS.go_to_page)
            .aria_keyshortcuts("Control+g")
            .mr(px(-10.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|reader, _, window, cx| {
                reader.ask_for_page(&GoToPage, window, cx);
            }))
            .child(place);
        let right = div().flex_1().flex().justify_end().child(place);
        self.cover(is_shown, div())
            .when(!is_shown, |it| it.opacity(0.0))
            .absolute()
            .bottom_0()
            .right_0()
            .left(self.panel_width())
            .h(px(FOOT))
            .px(px(MARGIN))
            .flex()
            .items_center()
            .gap_3()
            .text_xs()
            .text_color(theme.muted)
            .child(left)
            .children(back)
            .children(stay)
            .child(right)
    }

    fn place_text(&self) -> Option<String> {
        let numbers = self.page_numbers();
        let is_text = text_of(&self.typesetter.book).is_some();
        let numbers = numbers.filter(|_| is_text).map(|(page, count)| {
            format!("{} {page} / {count} · {}", TEXTS.page, self.progress())
        });
        Some(numbers.unwrap_or_else(|| self.progress()))
    }

    fn page_menu(&self) -> Option<Div> {
        let (_, count) = self.page_numbers().filter(|_| self.is_asking_for_page)?;
        let field = div().w(px(72.0)).child(self.wanted_page.clone());
        Some(
            floating(self.theme())
                .bottom(px(FOOT - 4.0))
                .right(px(MARGIN - 12.0))
                .flex_row()
                .items_center()
                .gap_2()
                .px_3()
                .child(TEXTS.go_to_page)
                .child(field)
                .child(format!("/ {count}")),
        )
    }

    /// The share of a text that is read, or the numbers of the pages in view.
    fn progress(&self) -> String {
        let count = self.pages.pages.len();
        let view = self.pages_in_view();
        let Some(text) = text_of(&self.typesetter.book) else {
            let first = view.start + 1;
            return match view.len() {
                1 => format!("{first} / {count}"),
                _ => format!("{first}–{} / {count}", view.end),
            };
        };
        let part = &text.sections[self.pages.section.number].part;
        let share = view.end as f64 / count as f64;
        let read = share * (part.end - part.start) + part.start;
        format!("{} %", (read * 100.0).round())
    }

    fn panel(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let theme = self.theme();
        let panel = self.panel?;
        let (title, content) = match panel {
            Panel::Contents => (TEXTS.contents, self.contents(cx)),
            Panel::Marks => (TEXTS.marks, self.mark_list(cx)),
            Panel::Search => (TEXTS.search, self.results(cx)),
        };
        let close = theme.icon_button("close panel", TEXTS.close, icon!("x"), false);
        let close = close.on_click(cx.listener(|reader, _, window, cx| {
            reader.open_panel(None, window, cx);
        }));
        let head = div()
            .h(px(HEAD))
            .flex_none()
            .pl(px(10.0))
            .flex()
            .items_center()
            .child(div().flex_1().font_family(SERIF).text_xl().child(title))
            .child(close);
        Some(
            div()
                .id("panel")
                .role(Role::Complementary)
                .aria_label(title)
                .absolute()
                .left_0()
                .top_0()
                .w(px(PANEL_WIDTH))
                .h_full()
                .px_3()
                .flex()
                .flex_col()
                .occlude()
                .bg(theme.side)
                .child(head)
                .children(
                    (panel == Panel::Search)
                        .then(|| div().pb_3().child(self.query.clone())),
                )
                .child(content),
        )
    }

    fn contents(&self, cx: &mut Context<Self>) -> AnyElement {
        let count = self.contents_of_book().len();
        let rows = cx.processor(|reader: &mut Self, rows: Range<usize>, _, cx| {
            let theme = reader.theme();
            let open = reader.chapter_number(reader.pages.start_of(reader.page));
            let row = |number: usize| {
                let chapter = &reader.contents_of_book()[number];
                let target: Arc<str> = chapter.target.as_str().into();
                let is_open = open == Some(number);
                let name = div().min_w_0().truncate().child(chapter.title.clone());
                theme
                    .button(number, chapter.title.clone(), is_open)
                    .w_full()
                    .pl(px(8.0 + 16.0 * chapter.depth.min(6) as f32))
                    .on_click(cx.listener(move |reader, _, window, cx| {
                        window.focus(&reader.focus, cx);
                        reader.follow(target.clone(), cx);
                    }))
                    .child(name)
            };
            rows.map(row).collect::<Vec<_>>()
        });
        uniform_list("contents", count, rows)
            .flex_1()
            .min_h_0()
            .into_any_element()
    }

    fn mark_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme();
        let marks = self.marks.iter().map(|mark| {
            let sign = match mark.is_bookmark {
                true => icon(icon!("bookmark"), theme.muted)
                    .size(px(16.0))
                    .into_any_element(),
                false => {
                    let color = rgb(MARK_COLORS[mark.color].1);
                    let bar = div().w(px(3.0)).h_full().rounded_xs().bg(color);
                    bar.into_any_element()
                }
            };
            let place = mark.place;
            let shown = match text_of(&self.typesetter.book) {
                None if mark.text.is_empty() => {
                    format!("{} {}", TEXTS.page, place.block + 1)
                }
                _ => excerpt(&mark.text),
            };
            let text = div().line_clamp(3).text_ellipsis().child(shown.clone());
            let note = (!mark.note.is_empty()).then(|| {
                let note = div().pt_1().text_xs().text_color(theme.muted);
                note.line_clamp(3).text_ellipsis().child(mark.note.clone())
            });
            let removed = mark.item.clone();
            let remove = theme
                .icon_button("remove", TEXTS.remove, icon!("trash"), false)
                .px_1()
                .h(px(28.0))
                .on_click(cx.listener(move |reader, _, window, cx| {
                    cx.stop_propagation();
                    window.focus(&reader.focus, cx);
                    reader.remove_mark(&removed, cx);
                }));
            theme
                .button(SharedString::from(&mark.item), shown, false)
                .h_auto()
                .py_2()
                .items_start()
                .on_click(cx.listener(move |reader, _, window, cx| {
                    window.focus(&reader.focus, cx);
                    reader.jump(cx, move |_| Some(place));
                }))
                .child(div().w(px(16.0)).h(px(20.0)).flex_none().child(sign))
                .child(div().flex_1().min_w_0().child(text).children(note))
                .child(remove)
        });
        let marks: Vec<_> = marks.collect();
        let empty = marks.is_empty().then(|| {
            let empty = div().px(px(10.0)).text_color(theme.muted);
            empty.child(TEXTS.no_marks)
        });
        div()
            .id("marks")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_1()
            .children(marks)
            .children(empty)
            .into_any_element()
    }

    fn results(&self, cx: &mut Context<Self>) -> AnyElement {
        let rows = cx.processor(|reader: &mut Self, rows: Range<usize>, _, cx| {
            let theme = reader.theme();
            let row = |number: usize| {
                let Found {
                    place,
                    end,
                    before,
                    text,
                    after,
                } = &reader.found[number];
                let (place, end) = (*place, *end);
                let shown = format!("{before}{text}{after}").replace(['\n', '\t'], " ");
                let hit = before.len()..before.len() + text.len();
                let style = gpui::HighlightStyle {
                    color: Some(Hsla::from(theme.text)),
                    font_weight: Some(gpui::FontWeight::SEMIBOLD),
                    ..Default::default()
                };
                let line = gpui::StyledText::new(shown.clone());
                let line = line.with_highlights([(hit, style)]);
                theme
                    .button(number, shown, false)
                    .w_full()
                    .h(px(56.0))
                    .text_color(theme.muted)
                    .on_click(cx.listener(move |reader, _, window, cx| {
                        window.focus(&reader.focus, cx);
                        reader.jump(cx, move |_| Some(place));
                        let start = (place.block, place.byte);
                        reader.hit = Some((place.section, start..(place.block, end)));
                    }))
                    .child(div().min_w_0().line_clamp(2).text_ellipsis().child(line))
            };
            rows.map(row).collect::<Vec<_>>()
        });
        uniform_list("results", self.found.len(), rows)
            .flex_1()
            .min_h_0()
            .into_any_element()
    }

    /// What can be done with the selected text, above or below it.
    fn selection_bar(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let theme = self.theme();
        let selection = self.selection.as_ref().filter(|it| !it.is_dragged)?;
        let areas = self.selected_areas(&selection.range(), window);
        let first = areas.first()?;
        let bottom = areas.iter().map(|area| area.bottom()).max()?;

        let window_size = window.viewport_size();
        let width = px(if selection.has_note { 320.0 } else { 252.0 });
        let left = first.left().min(window_size.width - width - px(12.0));
        let mark = self
            .marks
            .iter()
            .find(|it| Some(&it.item) == selection.mark.as_ref());
        let colors = MARK_COLORS.iter().zip(TEXTS.colors()).enumerate();
        let colors = colors.map(|(number, ((name, color), label))| {
            let is_chosen = mark.is_some_and(|mark| mark.color == number);
            let dot = div().size(px(18.0)).rounded_full().bg(rgb(*color));
            theme
                .button(*name, label, is_chosen)
                .on_click(cx.listener(move |reader, _, _, cx| {
                    reader.highlight(number, cx);
                }))
                .child(dot)
        });
        let note = theme
            .icon_button("note", TEXTS.note, icon!("pencil-line"), false)
            .on_click(cx.listener(|reader, _, window, cx| reader.write_note(window, cx)));
        let last = match mark {
            Some(mark) => {
                let item = mark.item.clone();
                theme
                    .icon_button("remove mark", TEXTS.remove, icon!("trash"), false)
                    .on_click(cx.listener(move |reader, _, window, cx| {
                        window.focus(&reader.focus, cx);
                        reader.remove_mark(&item, cx);
                    }))
            }
            None => theme
                .icon_button("copy", TEXTS.copy, icon!("copy"), false)
                .on_click(cx.listener(|reader, _, window, cx| {
                    window.focus(&reader.focus, cx);
                    reader.copy(&CopyText, window, cx);
                })),
        };
        let buttons = div().flex().children(colors).child(div().flex_1());
        let is_above = first.top() > px(HEAD + 48.0);
        let bar = floating(theme)
            .id("selection")
            .role(Role::Toolbar)
            .aria_label(TEXTS.marks)
            .left(left.max(px(12.0)))
            .w(width)
            .child(buttons.child(note).child(last))
            .children(selection.has_note.then(|| self.note.clone()));
        Some(match is_above {
            true => bar.bottom(window_size.height - first.top() + px(8.0)),
            false => bar.top(bottom + px(8.0)),
        })
    }

    /// Where the lines of a text are in the window.
    pub(super) fn selected_areas(
        &self,
        range: &Range<Spot>,
        window: &Window,
    ) -> Vec<Bounds<Pixels>> {
        let mut areas = Vec::new();
        for page in self.pages_in_view() {
            let origin = point(self.page_left(page, window), self.pages.style.top);
            for piece in &self.pages.pages[page] {
                let part = part_of(range, piece.block, piece.range.clone());
                let boxes = piece.boxes(&part).into_iter();
                areas.extend(boxes.map(|area| {
                    let top = point(area.start, piece.bounds.top());
                    let size = size(area.end - area.start, piece.bounds.size.height);
                    Bounds::new(top, size) + origin
                }));
            }
        }
        areas
    }

    fn look_menu(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        if !self.is_look_open {
            return None;
        }
        let theme = self.theme();
        let look = self.pages.style.look;
        let choice =
            |id: SharedString, label: SharedString, is_chosen: bool, look: Look| {
                theme
                    .button(id, label, is_chosen)
                    .role(Role::RadioButton)
                    .flex_1()
                    .justify_center()
                    .on_click(cx.listener(move |reader, _, window, cx| {
                        reader.change_look(look, window, cx);
                    }))
            };
        let row = |label: &'static str, id: &'static str| {
            let row = div().id(id).role(Role::RadioGroup).aria_label(label);
            row.flex().gap_1()
        };

        let sizes = [(TEXTS.smaller, 15.0, -1.0), (TEXTS.larger, 22.0, 1.0)];
        let sizes = sizes.map(|(label, letter, step)| {
            let size = look.size + step;
            choice(label.into(), label.into(), false, Look { size, ..look })
                .role(Role::Button)
                .child(div().font_family(SERIF).text_size(px(letter)).child("A"))
        });
        let typefaces = TYPEFACES.iter().enumerate().map(|(typeface, name)| {
            let is_chosen = look.typeface == typeface;
            let sample = div().font_family(*name).text_size(px(15.0)).child(*name);
            let look = Look { typeface, ..look };
            choice((*name).into(), (*name).into(), is_chosen, look)
                .flex_none()
                .justify_start()
                .child(sample)
        });
        let spacings = (0..SPACINGS.len()).map(|spacing| {
            let is_chosen = look.spacing == spacing;
            let label = format!("{} {}", TEXTS.spacing, spacing + 1);
            let lines = [(); 3].map(|()| div().h(px(1.0)).w(px(18.0)).bg(theme.text));
            let sample = div().flex().flex_col().gap(px(3.0 + 2.0 * spacing as f32));
            let look = Look { spacing, ..look };
            choice(label.clone().into(), label.into(), is_chosen, look)
                .child(sample.children(lines))
        });
        let widths = (0..WIDTHS.len()).map(|width| {
            let is_chosen = look.width == width;
            let label = format!("{} {}", TEXTS.width, width + 1);
            let page = div().h(px(18.0)).w(px(12.0 + 7.0 * width as f32));
            let page = page.rounded_xs().border_1().border_color(theme.text);
            let look = Look { width, ..look };
            choice(label.clone().into(), label.into(), is_chosen, look).child(page)
        });
        let colors = [
            (Colors::Light, TEXTS.light),
            (Colors::Sepia, TEXTS.sepia),
            (Colors::Dark, TEXTS.dark),
        ];
        let colors = colors.map(|(colors, label)| {
            let is_chosen = theme == colors.theme();
            let sample = div().size(px(22.0)).rounded_full().border_1();
            let sample = sample.border_color(theme.muted).bg(colors.theme().page);
            let look = Look {
                colors: Some(colors),
                ..look
            };
            choice(label.into(), label.into(), is_chosen, look).child(sample)
        });
        Some(
            floating(theme)
                .id("look menu")
                .role(Role::Group)
                .aria_label(TEXTS.look)
                .top(px(HEAD - 8.0))
                .right(px(12.0))
                .w(px(248.0))
                .p_2()
                .gap_2()
                .child(row(TEXTS.page_colors, "colors").children(colors))
                .when(text_of(&self.typesetter.book).is_some(), |menu| {
                    let typefaces = row(TEXTS.typeface, "typefaces").children(typefaces);
                    menu.child(row(TEXTS.size, "sizes").children(sizes))
                        .child(typefaces.flex_col())
                        .child(row(TEXTS.spacing, "spacings").children(spacings))
                        .child(row(TEXTS.width, "widths").children(widths))
                }),
        )
    }
}

/// Lies above the pages.
pub(super) fn floating(theme: Theme) -> Div {
    div()
        .absolute()
        .occlude()
        .p_1()
        .flex()
        .flex_col()
        .rounded_lg()
        .bg(theme.side)
        .border_1()
        .border_color(theme.hairline())
        .shadow(shadow(8.0))
}

impl Render for Reader {
    fn render(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = self.theme();
        for field in [&self.query, &self.note, &self.wanted_page] {
            field.update(cx, |field, _| field.theme = Some(theme));
        }
        self.load_pictures(window, cx);
        self.load_pages(window, cx);
        self.load_enlarged(window, cx);
        let enlarged = self.enlarged_page(window, cx);
        let is_reading = enlarged.is_none();
        div()
            .id("reader")
            .key_context("Reader")
            .size_full()
            .relative()
            .bg(theme.page)
            .text_color(theme.text)
            .on_action(cx.listener(Self::leave))
            .on_action(cx.listener(Self::go_back))
            .on_action(cx.listener(Self::toggle_bookmark))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::save_enlarged))
            .on_action(cx.listener(Self::ask_for_page))
            .on_action(cx.listener(Self::toggle_full_screen))
            .on_action(cx.listener(|reader, _: &Find, window, cx| {
                reader.open_panel(Some(Panel::Search), window, cx);
            }))
            .on_action(cx.listener(|reader, _: &Contents, window, cx| {
                reader.open_panel(Some(Panel::Contents), window, cx);
            }))
            .on_action(cx.listener(|reader, _: &Marks, window, cx| {
                reader.open_panel(Some(Panel::Marks), window, cx);
            }))
            .on_action(cx.listener(|reader, _: &Larger, window, cx| {
                reader.enlarge(true, window, cx);
            }))
            .on_action(cx.listener(|reader, _: &Smaller, window, cx| {
                reader.enlarge(false, window, cx);
            }))
            .on_action(cx.listener(|reader, _: &WholePage, _, cx| {
                reader.show_whole_page(cx);
            }))
            .on_key_down(cx.listener(Self::pressed))
            .children(enlarged)
            .when(is_reading, |it| {
                it.child(self.pages(window, cx))
                    .child(self.controls(window, cx))
                    .child(self.foot(window, cx))
                    .children(self.panel(cx))
                    .children(self.selection_bar(window, cx).map(deferred))
                    .children(self.look_menu(cx).map(deferred))
                    .children(self.footnote_box(window, cx).map(deferred))
                    .children(self.page_menu().map(deferred))
            })
    }
}
