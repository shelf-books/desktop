// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

//! What lies above the pages: a note, or a picture or table in the whole window.

use super::{page_view::KEY_STEP, *};
use formats::Kind;
use gpui::{Image, ImageFormat, RenderImage, ScrollHandle};

const NOTE_WIDTH: f32 = 400.0;
const NOTE_HEIGHT: f32 = 260.0;
const NOTE_PADDING: f32 = 16.0;
/// In `em`.
const NARROWEST_CELL: f32 = 9.0;
/// Smaller pictures only decorate the text.
const SMALLEST_PICTURE: f32 = 48.0;

/// Blocks on a page of their own, which is as high as they need.
#[derive(Clone)]
struct Sheet {
    pages: Arc<Pages>,
    size: Size<Pixels>,
}

pub struct Footnote {
    link: Spot,
    target: Arc<str>,
    sheet: Sheet,
}

#[derive(Clone)]
enum Subject {
    Picture { path: String, description: String },
    Table(Vec<Block>),
}

enum Drawn {
    /// With its size in the book.
    Picture(Size<f32>, Arc<RenderImage>),
    Table(Sheet),
    Broken,
}

/// The size, the window and the look it is drawn for.
type DrawnFor = (f32, Size<Pixels>, PageStyle);

/// How large it is and where is in `Reader::page_view`, which text does not use.
pub struct Enlarged {
    subject: Subject,
    drawn: Option<(DrawnFor, Drawn)>,
    drawing: Option<Task<()>>,
    is_copied: bool,
}

impl Sheet {
    fn new(typesetter: &Typesetter, blocks: Vec<Block>, width: Pixels) -> Option<Self> {
        let pages = typesetter.sheet(blocks, width)?;
        let bottoms = pages.pages[0].iter().map(|piece| piece.bounds.bottom());
        let height = bottoms.reduce(Pixels::max)?;
        Some(Self {
            pages: Arc::new(pages),
            size: size(width, height),
        })
    }
}

impl Subject {
    fn draw(
        &self,
        typesetter: &Typesetter,
        view: Size<Pixels>,
        zoom: f32,
        scale: f32,
    ) -> Result<Drawn> {
        let blocks = match self {
            Subject::Picture { path, .. } => {
                let text = text_of(&typesetter.book).context("Only text has pictures")?;
                let bytes = text.image(path)?;
                let natural = covers::natural_size(&bytes, &typesetter.svg)?;
                let shown = fitting(natural, view).map(|it| f32::from(it) * zoom * scale);
                let shown = covers::limited(shown);
                let picture = covers::picture(&bytes, shown, &typesetter.svg)?;
                return Ok(Drawn::Picture(natural, picture));
            }
            Subject::Table(blocks) => blocks,
        };
        let mut typesetter = typesetter.clone();
        typesetter.style.look.size *= zoom;
        let cells = blocks.iter().map(|it| it.text.split('\t').count()).max();
        let narrowest = NARROWEST_CELL * typesetter.style.look.size;
        let width = px(cells.unwrap_or(1) as f32 * narrowest);
        let width = width.max(view.width - px(2.0 * MARGIN));
        let sheet = Sheet::new(&typesetter, blocks.clone(), width);
        sheet.map(Drawn::Table).context("The table is empty")
    }

    fn copy(&self, typesetter: &Typesetter) -> Result<ClipboardItem> {
        let path = match self {
            Subject::Table(rows) => {
                return Ok(ClipboardItem::new_string(separated(rows, "\t")));
            }
            Subject::Picture { path, .. } => path,
        };
        let text = text_of(&typesetter.book).context("Only text has pictures")?;
        // The only format that all programs take.
        let bytes = covers::png(&text.image(path)?, &typesetter.svg)?;
        let image = Image::from_bytes(ImageFormat::PNG, bytes);
        Ok(ClipboardItem::new_image(&image))
    }

    /// The name and content of a file with it: the picture of the book, or a CSV.
    fn file(&self, book: &Book) -> Result<(String, Vec<u8>)> {
        let path = match self {
            Subject::Table(rows) => {
                let name = format!("{}.csv", TEXTS.table);
                return Ok((name, separated(rows, ",").into_bytes()));
            }
            Subject::Picture { path, .. } => path,
        };
        let text = text_of(book).context("Only text has pictures")?;
        let bytes = text.image(path)?;
        let name = path.rsplit('/').next().unwrap_or_default();
        let name = name.split('.').next().unwrap_or_default();
        let name = if name.is_empty() { TEXTS.picture } else { name };
        Ok((format!("{name}.{}", covers::ending(&bytes)?), bytes))
    }

    fn label(&self) -> SharedString {
        match self {
            Subject::Picture { description, .. } if !description.is_empty() => {
                description.into()
            }
            Subject::Picture { .. } => TEXTS.picture.into(),
            Subject::Table(_) => TEXTS.table.into(),
        }
    }
}

fn fitting(natural: Size<f32>, view: Size<Pixels>) -> Size<Pixels> {
    let scale = f32::from(view.width) / natural.width;
    let scale = scale.min(f32::from(view.height) / natural.height);
    natural.map(|side| px(side * scale))
}

/// A table for other programs.
fn separated(rows: &[Block], separator: &str) -> String {
    let cell = |text: &str| match text.contains(['"', '\n', ',', ';']) {
        true => format!("\"{}\"", text.replace('"', "\"\"")),
        false => text.into(),
    };
    let row = |row: &Block| {
        let text = row.text.replace('\u{ad}', "");
        text.split('\t').map(cell).collect::<Vec<_>>()
    };
    let lines = rows.iter().map(|it| row(it).join(separator) + "\n");
    lines.collect()
}

impl Reader {
    /// Shows the note of a link beside it, or goes to where the link leads.
    pub(super) fn open_link(
        &mut self,
        link: Spot,
        target: Arc<str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut typesetter = self.typesetter.clone();
        typesetter.style.look.size *= 0.9;
        let pages = self.pages.clone();
        let work = async move {
            let block = pages.section.blocks.get(link.0)?;
            let blocks = text_of(&typesetter.book)?.note(block, link.1)?;
            Sheet::new(&typesetter, blocks, px(NOTE_WIDTH - 2.0 * NOTE_PADDING))
        };
        let work = cx.background_spawn(work);
        self.noting = cx.spawn_in(window, async move |reader, cx| {
            let sheet = work.await;
            let show =
                |reader: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                    let Some(sheet) = sheet else {
                        return reader.follow(target, cx);
                    };
                    reader.scroll = ScrollHandle::new();
                    reader.footnote = Some(Footnote {
                        link,
                        target,
                        sheet,
                    });
                    window.focus(&reader.above, cx);
                    cx.notify();
                };
            reader.update_in(cx, show).ok();
        });
    }

    fn enlarge_subject(
        &mut self,
        subject: Subject,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_selection(cx);
        self.footnote = None;
        self.scroll = ScrollHandle::new();
        self.page_view = PageView::default();
        self.enlarged = Some(Enlarged {
            subject,
            drawn: None,
            drawing: None,
            is_copied: false,
        });
        window.focus(&self.above, cx);
        cx.notify();
    }

    /// Closes a note or what is enlarged, and returns whether there was one.
    pub(super) fn close_above(&mut self, cx: &mut Context<Self>) -> bool {
        self.noting = Task::ready(());
        let had_note = self.footnote.take().is_some();
        let Some(enlarged) = self.enlarged.take() else {
            return had_note;
        };
        self.page_view = PageView::default();
        if let Some((_, Drawn::Picture(_, picture))) = enlarged.drawn {
            cx.drop_image(picture, None);
        }
        true
    }

    /// The part of the window for what is enlarged.
    pub(super) fn enlarged_view(window: &Window) -> Bounds<Pixels> {
        let Size { width, height } = window.viewport_size();
        let size = size(width, height - px(HEAD + FOOT));
        Bounds::new(point(px(0.0), px(HEAD)), size)
    }

    /// Where the enlarged picture is while it is not moved.
    pub(super) fn enlarged_area(&self, window: &Window) -> Option<Bounds<Pixels>> {
        let (_, drawn) = self.enlarged.as_ref()?.drawn.as_ref()?;
        let Drawn::Picture(natural, _) = drawn else {
            return None;
        };
        let view = Self::enlarged_view(window);
        let zoom = self.page_view.zoom;
        let size = fitting(*natural, view.size).map(|side| side * zoom);
        Some(Bounds::centered_at(view.center(), size))
    }

    /// Draws again after another size was chosen. Until then the last one is stretched.
    pub(super) fn load_enlarged(&mut self, window: &Window, cx: &mut Context<Self>) {
        let view = Self::enlarged_view(window).size;
        let (zoom, scale) = (self.page_view.zoom, window.scale_factor());
        let wanted = (zoom, view, self.typesetter.style);
        let Some(enlarged) = &mut self.enlarged else {
            return;
        };
        let is_drawn = enlarged.drawn.as_ref().is_some_and(|it| it.0 == wanted);
        if is_drawn || enlarged.drawing.is_some() {
            return;
        }
        let (subject, typesetter) = (enlarged.subject.clone(), self.typesetter.clone());
        enlarged.drawing = Some(cx.spawn(async move |reader, cx| {
            let draw = async move { subject.draw(&typesetter, view, zoom, scale) };
            let drawn = cx.background_spawn(draw).await.unwrap_or(Drawn::Broken);
            let keep = |reader: &mut Self, cx: &mut Context<Self>| {
                let Some(enlarged) = &mut reader.enlarged else {
                    return;
                };
                enlarged.drawing = None;
                let old = enlarged.drawn.replace((wanted, drawn));
                if let Some((_, Drawn::Picture(_, old))) = old {
                    cx.drop_image(old, None);
                }
                cx.notify();
            };
            reader.update(cx, keep).ok();
        }));
    }

    /// Whether the key was for what lies above the pages, also if a button there has
    /// the focus.
    pub(super) fn move_above(
        &mut self,
        key: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.enlarged.is_none() && self.footnote.is_none() {
            return false;
        }
        let is_arrow = ["left", "right", "up", "down"].contains(&key);
        if self.enlarged_area(window).is_some() {
            return is_arrow && self.move_by_key(key, window, cx);
        }
        let page = self.scroll.bounds().size.height * 0.9;
        let step = px(KEY_STEP);
        let distance = match key {
            "left" => point(step, px(0.0)),
            "right" => point(-step, px(0.0)),
            "up" => point(px(0.0), step),
            "down" => point(px(0.0), -step),
            "pageup" => point(px(0.0), page),
            "pagedown" => point(px(0.0), -page),
            _ => return false,
        };
        let end = self.scroll.max_offset();
        let offset = self.scroll.offset() + distance;
        self.scroll.set_offset(point(
            offset.x.clamp(-end.x, px(0.0)),
            offset.y.clamp(-end.y, px(0.0)),
        ));
        cx.notify();
        true
    }

    pub(super) fn copy_enlarged(&mut self, cx: &mut Context<Self>) {
        let Some(enlarged) = &self.enlarged else {
            return;
        };
        let (subject, typesetter) = (enlarged.subject.clone(), self.typesetter.clone());
        let work = async move { subject.copy(&typesetter) };
        let work = cx.background_spawn(work);
        cx.spawn(async move |reader, cx| {
            let copied = work.await;
            let keep = |reader: &mut Self, cx: &mut Context<Self>| match copied {
                Ok(item) => {
                    cx.write_clipboard(ClipboardKind::Standard, item);
                    if let Some(enlarged) = &mut reader.enlarged {
                        enlarged.is_copied = true;
                    }
                    cx.notify();
                }
                Err(error) => cx.emit(ReaderEvent::Failed(error)),
            };
            reader.update(cx, keep).ok();
        })
        .detach();
    }

    pub(super) fn save_enlarged(
        &mut self,
        _: &Save,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(enlarged) = &self.enlarged else {
            return;
        };
        let subject = enlarged.subject.clone();
        let book = self.typesetter.book.clone();
        let work = async move { subject.file(&book) };
        let work = cx.background_spawn(work);
        cx.spawn(async move |reader, cx| {
            let save = async {
                let (name, bytes) = work.await?;
                let folder = dirs::picture_dir().or_else(dirs::home_dir);
                let folder = folder.unwrap_or_default();
                let ask = |_: &mut Self, cx: &mut Context<Self>| {
                    cx.prompt_for_new_path(&folder, Some(&name))
                };
                let path = reader.update(cx, ask)?;
                let Some(path) = path.await.unwrap_or(Ok(None))? else {
                    return Ok(());
                };
                let write = async move { fs::write(path, bytes) };
                Ok(cx.background_spawn(write).await?)
            };
            if let Err(error) = save.await {
                let show = |_: &mut Self, cx: &mut Context<Self>| {
                    cx.emit(ReaderEvent::Failed(error));
                };
                reader.update(cx, show).ok();
            }
        })
        .detach();
    }

    fn draw_sheet(&self, sheet: &Sheet, cx: &mut Context<Self>) -> Div {
        let (reader, pages) = (cx.entity(), sheet.pages.clone());
        let drawn = canvas(
            |_, _, _| (),
            move |area, (), window, cx| {
                let view = window.content_mask().bounds;
                let pieces = pages.pages[0].iter();
                let pieces =
                    pieces.filter(|it| (it.bounds + area.origin).intersects(&view));
                reader.update(cx, |reader, cx| {
                    pieces.for_each(|it| reader.draw_piece(it, area.origin, window, cx));
                });
            },
        );
        div()
            .flex_none()
            .w(sheet.size.width)
            .h(sheet.size.height)
            .child(drawn.size_full())
    }

    /// The pictures and tables in view can be pressed. They look as in the book.
    pub(super) fn enlarge_buttons(
        &self,
        are_controls_shown: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = self.theme();
        let blocks = &self.pages.section.blocks;
        let is_table = |block: usize| {
            let block = blocks.get(block);
            block.is_some_and(|it| it.kind == Kind::Row && it.text.contains('\t'))
        };
        let mut buttons = Vec::new();
        let mut last_table = None;
        for page in self.pages_in_view() {
            let origin = point(self.page_left(page, window), self.pages.style.top);
            for piece in &self.pages.pages[page] {
                let area = piece.bounds + origin;
                let block = piece.block;
                if let Content::Picture(path) = &piece.content
                    && area.size.width.min(area.size.height) >= px(SMALLEST_PICTURE)
                    && let Some(Kind::Image { description, .. }) =
                        blocks.get(block).map(|it| &it.kind)
                {
                    let subject = Subject::Picture {
                        path: path.clone(),
                        description: description.clone(),
                    };
                    let button = div()
                        .id(("picture", block))
                        .role(Role::Button)
                        .aria_label(format!("{}: {}", TEXTS.enlarge, subject.label()))
                        .focusable()
                        .tab_stop(true)
                        .absolute()
                        .left(area.left())
                        .top(area.top())
                        .w(area.size.width)
                        .h(area.size.height)
                        .cursor_pointer()
                        .border_2()
                        .border_color(gpui::transparent_black())
                        .focus_visible(move |it| it.border_color(theme.accent))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation()
                        })
                        .on_click(cx.listener(move |reader, _, window, cx| {
                            reader.enlarge_subject(subject.clone(), window, cx);
                        }));
                    buttons.push(button.into_any_element());
                }

                if !is_table(block) || last_table == Some(block) {
                    continue;
                }
                let is_new = last_table.is_none_or(|last| last + 1 != block);
                last_table = Some(block);
                if !is_new {
                    continue;
                }
                let label = format!("{}: {}", TEXTS.enlarge, TEXTS.table);
                let right = origin.x + self.pages.style.page.width;
                let button = theme
                    .icon_button(("table", block), label, icon!("maximize-2"), false)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |reader, _, window, cx| {
                        let blocks = &reader.pages.section.blocks;
                        let is_row = |it: &&Block| it.kind == Kind::Row;
                        let before = blocks[..block].iter().rev().take_while(is_row);
                        let start = block - before.count();
                        let rows = blocks[start..].iter().take_while(is_row);
                        let rows = Subject::Table(rows.cloned().collect());
                        reader.enlarge_subject(rows, window, cx);
                    }));
                let button = div()
                    .absolute()
                    .left(right + px(8.0))
                    .top(area.top())
                    .when(!are_controls_shown, |it| it.opacity(0.0))
                    .child(button);
                buttons.push(button.into_any_element());
            }
        }
        buttons
    }

    pub(super) fn footnote_box(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let theme = self.theme();
        let Footnote {
            link,
            target,
            sheet,
        } = self.footnote.as_ref()?;
        let (block, byte) = *link;
        let areas = self.selected_areas(&(*link..(block, byte + 1)), window);
        let area = areas.first()?;
        let target = target.clone();
        let show = theme
            .button("show note", TEXTS.show_in_book, false)
            .text_xs()
            .text_color(theme.muted)
            .on_click(cx.listener(move |reader, _, window, cx| {
                window.focus(&reader.focus, cx);
                reader.follow(target.clone(), cx);
            }))
            .child(TEXTS.show_in_book);
        let end = (usize::MAX, 0);
        let text = div()
            .id("note text")
            .role(Role::Note)
            .aria_label(sheet.pages.text(&((0, 0)..end)))
            .track_focus(&self.above)
            .max_h(px(NOTE_HEIGHT))
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(self.draw_sheet(sheet, cx));

        let window_size = window.viewport_size();
        let left = window_size.width - px(NOTE_WIDTH + 12.0);
        let left = (area.center().x - px(NOTE_WIDTH / 2.0)).min(left);
        let note = view::floating(theme)
            .id("footnote")
            .left(left.max(px(12.0)))
            .w(px(NOTE_WIDTH))
            .child(div().px(px(NOTE_PADDING - 4.0)).pt_2().child(text))
            .child(div().flex().justify_end().child(show));
        let is_above = area.center().y > window_size.height / 2.0;
        Some(match is_above {
            true => note.bottom(window_size.height - area.top() + px(8.0)),
            false => note.top(area.bottom() + px(8.0)),
        })
    }

    pub(super) fn enlarged_page(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let theme = self.theme();
        let enlarged = self.enlarged.as_ref()?;
        let content = match enlarged.drawn.as_ref().map(|(_, drawn)| drawn) {
            None => None,
            Some(Drawn::Picture(_, picture)) => {
                let area = self.enlarged_area(window)? + self.offset(window);
                let picture = picture.clone();
                let drawn = canvas(
                    |_, _, _| (),
                    move |area, (), window, _| {
                        // Many drawings are black on nothing.
                        window.paint_quad(fill(area, Colors::Light.theme().page));
                        let corners = px(0.0).into();
                        window
                            .paint_image(area, area, corners, picture.clone(), 0, false)
                            .ok();
                    },
                );
                let drawn = drawn.absolute().left(area.left()).top(area.top());
                let drawn = drawn.w(area.size.width).h(area.size.height);
                Some(drawn.into_any_element())
            }
            Some(Drawn::Table(sheet)) => {
                let table = div()
                    .id("table")
                    .absolute()
                    .top(px(HEAD))
                    .bottom_0()
                    .left(px(MARGIN))
                    .right(px(MARGIN))
                    .overflow_scroll()
                    .track_scroll(&self.scroll)
                    .child(self.draw_sheet(sheet, cx));
                Some(table.into_any_element())
            }
            Some(Drawn::Broken) => {
                let text = div().size_full().flex().items_center().justify_center();
                let text = text.text_color(theme.muted).child(TEXTS.broken_picture);
                Some(text.into_any_element())
            }
        };

        let copy = match enlarged.is_copied {
            true => icon!("check"),
            false => icon!("copy"),
        };
        let button = |label, picture, key: &str| {
            let button = theme.icon_button(label, label, picture, false);
            button.aria_keyshortcuts(key.to_owned())
        };
        let buttons = view::floating(theme)
            .flex_row()
            .top(px(8.0))
            .right(px(12.0))
            .child(
                button(TEXTS.smaller, icon!("zoom-out"), "Control+-").on_click(
                    cx.listener(|reader, _, window, cx| {
                        reader.enlarge(false, window, cx);
                    }),
                ),
            )
            .child(
                button(TEXTS.larger, icon!("zoom-in"), "Control++").on_click(
                    cx.listener(|reader, _, window, cx| {
                        reader.enlarge(true, window, cx);
                    }),
                ),
            )
            .child(
                button(TEXTS.copy, copy, "Control+c")
                    .on_click(cx.listener(|reader, _, _, cx| reader.copy_enlarged(cx))),
            )
            .child(button(TEXTS.save, icon!("download"), "Control+s").on_click(
                cx.listener(|reader, _, window, cx| {
                    reader.save_enlarged(&Save, window, cx);
                }),
            ))
            .child(button(TEXTS.close, icon!("x"), "Escape").on_click(
                cx.listener(|reader, _, window, cx| reader.leave(&Leave, window, cx)),
            ));
        let caption = match &enlarged.subject {
            Subject::Picture { description, .. } => description.clone(),
            Subject::Table(_) => String::new(),
        };
        let is_movable = self.page_view.is_enlarged();
        let caption = (!caption.is_empty() && !is_movable).then(|| {
            let line = div()
                .absolute()
                .bottom_0()
                .w_full()
                .h(px(FOOT))
                .px(px(MARGIN));
            let line = line.flex().items_center().justify_center();
            line.text_xs()
                .text_color(theme.muted)
                .child(div().min_w_0().truncate().child(caption))
        });
        Some(
            div()
                .id("enlarged")
                .role(Role::Dialog)
                .aria_label(enlarged.subject.label())
                .track_focus(&self.above)
                .size_full()
                .relative()
                .overflow_hidden()
                .when(is_movable && self.enlarged_area(window).is_some(), |it| {
                    it.cursor(CursorStyle::OpenHand)
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|reader, event: &MouseDownEvent, _, _| {
                        reader.pressed = Some(event.position);
                    }),
                )
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|reader, _, _, _| {
                        (reader.pressed, reader.page_view.grabbed) = (None, None);
                    }),
                )
                .on_mouse_move(cx.listener(Self::drag))
                .on_scroll(cx.listener(|reader, event: &ScrollEvent, window, cx| {
                    let is_picture = reader.enlarged_area(window).is_some();
                    if is_picture || event.modifiers.secondary(cx) {
                        reader.zoom_by_wheel(event, window, cx);
                    }
                }))
                .children(content)
                .children(caption)
                .child(buttons),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{
        super::tests::{archive, open_file, wait},
        *,
    };
    use gpui::{Modifiers, TestAppContext, VisualTestContext};

    const DRAWING: &[u8] = b"<svg xmlns='http://www.w3.org/2000/svg' width='300' \
        height='200'><rect width='300' height='200' fill='#ff0000'/></svg>";

    /// A book with a picture, a note and a table.
    fn book() -> Vec<u8> {
        let story = "<p>The river ran past the mill.</p>".repeat(80);
        let text = format!(
            r##"<p>Word<a href="#n">[1]</a></p><img src="hill.svg" alt="A hill"/>
            <table><tr><td>a</td><td>b, c</td></tr><tr><td>d</td><td>"e"</td></tr></table>
            {story}<p id="n">1 The note</p>"##
        );
        let container = br#"<rootfile full-path="book.opf"/>"#;
        let package = br#"<package><item id="a" href="a.xhtml"/>
            <spine><itemref idref="a"/></spine></package>"#;
        archive(&[
            ("META-INF/container.xml", container),
            ("book.opf", package),
            ("a.xhtml", text.as_bytes()),
            ("hill.svg", DRAWING),
        ])
    }

    fn middle_of(
        reader: &Entity<Reader>,
        cx: &mut VisualTestContext,
        range: Range<Spot>,
    ) -> Point<Pixels> {
        cx.update(|window, cx| reader.read(cx).selected_areas(&range, window)[0].center())
    }

    #[gpui::test]
    fn shows_a_note_without_leaving_the_page(cx: &mut TestAppContext) {
        let (_folder, reader, mut cx) =
            open_file("a.epub", &book(), Value::Null, &[], cx);
        let cx = &mut cx;
        cx.run_until_parked_with_frame();
        let link = middle_of(&reader, cx, (0, 5)..(0, 6));
        cx.simulate_click(link, Modifiers::default());
        wait(&reader, cx, |reader| reader.footnote.is_some());
        reader.read_with(cx, |reader, _| {
            let pages = &reader.footnote.as_ref().unwrap().sheet.pages;
            assert_eq!(pages.text(&((0, 0)..(9, 0))), "1 The note");
            assert_eq!(reader.page, 0);
        });

        cx.simulate_keystrokes("escape");
        assert!(reader.read_with(cx, |reader, _| reader.footnote.is_none()));
        cx.simulate_keystrokes("right");
        assert!(reader.read_with(cx, |reader, _| reader.page) > 0);
    }

    #[gpui::test]
    fn enlarges_copies_and_saves_a_picture(cx: &mut TestAppContext) {
        let (folder, reader, mut cx) = open_file("a.epub", &book(), Value::Null, &[], cx);
        let cx = &mut cx;
        cx.run_until_parked_with_frame();
        let picture = cx.update(|window, cx| {
            let reader = reader.read(cx);
            let mut pieces = reader.pages.pages[0].iter();
            let is_picture = |it: &&Piece| matches!(it.content, Content::Picture(_));
            let picture = pieces.find(is_picture).unwrap().bounds.center();
            picture + point(reader.page_left(0, window), reader.pages.style.top)
        });
        cx.simulate_click(picture, Modifiers::default());
        let width = |reader: &Reader| match &reader.enlarged.as_ref()?.drawn {
            Some((_, Drawn::Picture(_, it))) => Some(i32::from(it.size(0).width)),
            _ => None,
        };
        wait(&reader, cx, |reader| width(reader) > Some(300));
        let before = reader.read_with(cx, |reader, _| width(reader));
        cx.simulate_keystrokes(secondary!("+"));
        wait(&reader, cx, |reader| width(reader) > before);

        cx.simulate_keystrokes(secondary!("c"));
        wait(&reader, cx, |reader| {
            reader.enlarged.as_ref().is_some_and(|it| it.is_copied)
        });
        let item = cx.update(|_, cx| cx.read_clipboard(ClipboardKind::Standard));
        let item = item.unwrap().into_entries().next();
        let Some(gpui::ClipboardEntry::Image(image)) = item else {
            panic!("no picture was copied");
        };
        let file = folder.path().join("saved.svg");
        cx.simulate_keystrokes(secondary!("s"));
        let start = std::time::Instant::now();
        while !cx.platform().did_prompt_for_new_path() {
            assert!(start.elapsed() < Duration::from_secs(120), "never asked");
            std::thread::sleep(Duration::from_millis(5));
            cx.run_until_parked();
        }
        let chosen = file.clone();
        cx.platform()
            .simulate_new_path_selection(move |_| Some(chosen));
        wait(&reader, cx, |_| {
            fs::read(&file).is_ok_and(|it| it == DRAWING)
        });

        let copied = image::load_from_memory(&image.bytes).unwrap().into_rgb8();
        assert_eq!(copied.dimensions(), (300, 200));
        assert_eq!(copied.get_pixel(9, 9).0, [255, 0, 0]);

        cx.simulate_keystrokes("escape");
        assert!(reader.read_with(cx, |reader, _| reader.enlarged.is_none()));
    }

    #[test]
    fn saves_the_picture_of_the_book_and_tables_as_csv() {
        let book = formats::open(book(), "a.epub").unwrap();
        let picture = Subject::Picture {
            path: "hill.svg".into(),
            description: String::new(),
        };
        let (name, content) = picture.file(&book).unwrap();
        assert_eq!((&*name, &*content), ("hill.svg", DRAWING));

        let blocks = text_of(&book).unwrap().section(0).unwrap().blocks;
        let rows = blocks.into_iter().filter(|it| it.kind == Kind::Row);
        let (_, content) = Subject::Table(rows.collect()).file(&book).unwrap();
        assert_eq!(content, b"a,\"b, c\"\nd,\"\"\"e\"\"\"\n");
    }
}
