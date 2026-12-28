// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

//! Breaks the text of a section into lines and those into pages. GPUI breaks text that
//! runs from right to left wrongly, but puts each single line into the right order.
//! PDFs and comics have pages of their own, here each is one piece.

use crate::{
    covers,
    theme::{Colors, FONT, SERIF, Theme},
};
use formats::{Align, Block, Book, Kind, Section, Style, Text};
use gpui::{
    Bounds, Font, FontFallbacks, FontStyle, FontWeight, Pixels, Point, ShapedLine, Size,
    SvgRenderer, TextRun, TextSystem, UnderlineStyle, WindowTextSystem, font, point, px,
    size,
};
use serde::{Deserialize, Serialize};
use std::{ops::Range, sync::Arc};
use unicode_bidi::{Direction, get_base_direction_full};
use unicode_linebreak::linebreaks;
use unicode_segmentation::UnicodeSegmentation;

pub const SIZES: Range<f32> = 12.0..40.0;
/// How high lines are, and how many letters wide a page is, about half of this in `em`.
pub const SPACINGS: [f32; 3] = [1.4, 1.6, 1.85];
pub const WIDTHS: [f32; 3] = [28.0, 33.0, 40.0];
pub const TYPEFACES: [&str; 3] = ["Literata", FONT, "Atkinson Hyperlegible"];

const HEADINGS: [f32; 6] = [1.8, 1.5, 1.25, 1.1, 1.0, 1.0];
const HEADING_SPACING: f32 = 1.25;
const MONOSPACED: [&str; 6] = [
    "Cascadia Mono",
    "Consolas",
    "Menlo",
    "Noto Sans Mono",
    "DejaVu Sans Mono",
    "Liberation Mono",
];
/// Makes a line run from right to left, also if it starts with a Latin word.
const RIGHT_TO_LEFT_MARK: &str = "\u{200f}";
const SOFT_HYPHEN: char = '\u{ad}';

/// How the user wants books to look. Stays on this device.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    pub size: f32,
    /// These are places in the lists above.
    pub spacing: usize,
    pub width: usize,
    pub typeface: usize,
    /// None follows the system.
    pub colors: Option<Colors>,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            size: 19.0,
            spacing: 1,
            width: 1,
            typeface: 0,
            colors: None,
        }
    }
}

impl Look {
    /// The file can have been edited by hand.
    pub fn valid(self) -> Self {
        Self {
            size: self.size.clamp(SIZES.start, SIZES.end),
            spacing: self.spacing.min(SPACINGS.len() - 1),
            width: self.width.min(WIDTHS.len() - 1),
            typeface: self.typeface.min(TYPEFACES.len() - 1),
            ..self
        }
    }
}

/// A block and a byte in its text.
pub type Spot = (usize, usize);

/// Text of one line, a picture or a line across the page.
pub struct Piece {
    pub block: usize,
    /// Empty for what is not text of the book, such as the number of a list entry.
    pub range: Range<usize>,
    pub bounds: Bounds<Pixels>,
    pub content: Content,
}

pub enum Content {
    Text {
        line: ShapedLine,
        /// Where to draw it, from the top of the piece.
        top: Pixels,
        /// How many bytes at the start of the line are not from the book.
        added: usize,
    },
    /// How to pronounce what is below it.
    Ruby {
        line: ShapedLine,
        top: Pixels,
    },
    Picture(String),
    Rule,
    /// All of a page of a PDF or comic. Its block has the number of the page.
    Page,
}

/// A section, ready to be drawn.
pub struct Pages {
    pub section: Section,
    /// Never empty.
    pub pages: Vec<Vec<Piece>>,
    pub style: PageStyle,
}

#[derive(Clone, Copy, PartialEq)]
pub struct PageStyle {
    pub look: Look,
    pub theme: Theme,
    pub page: Size<Pixels>,
    /// The space above it in the window.
    pub top: Pixels,
    /// How many pages are beside each other.
    pub columns: usize,
    pub gutter: Pixels,
    /// See `shape`.
    pub shape: Option<f32>,
}

/// Can be used on every thread.
#[derive(Clone)]
pub struct Typesetter {
    pub book: Arc<Book>,
    pub text_system: Arc<TextSystem>,
    pub svg: SvgRenderer,
    pub style: PageStyle,
}

/// Text that has the same size and height above the line.
struct Fragment {
    range: Range<usize>,
    runs: Vec<TextRun>,
    size: f32,
    raised: f32,
    is_ruby: bool,
}

/// Pieces beside each other.
struct Row {
    height: f32,
    pieces: Vec<Piece>,
}

/// Where the lines of a block can be.
#[derive(Clone, Copy)]
struct Column {
    left: f32,
    width: f32,
    indent: f32,
    right_to_left: bool,
}

/// None for PDFs and comics.
pub fn text_of(book: &Book) -> Option<&Text> {
    match &book.content {
        formats::Content::Text(text) => Some(text),
        formats::Content::Pages(_) => None,
    }
}

/// How wide a page is if it is one high. None for text, which fits into every page.
pub fn shape(book: &Book) -> Option<f32> {
    let formats::Content::Pages(pages) = &book.content else {
        return None;
    };
    // The cover often has another shape than all other pages.
    let size = pages.size(1).or_else(|_| pages.size(0));
    let shape = size.map(|(width, height)| width / height).ok();
    Some(shape.filter(|it| it.is_normal()).unwrap_or(2.0 / 3.0))
}

impl Typesetter {
    /// The first section from `number` on that can be read and has something to show.
    pub fn next(&self, number: usize) -> Option<Pages> {
        let count = text_of(&self.book).map_or(1, |text| text.sections.len());
        let sections = number..count;
        sections.into_iter().find_map(|number| self.pages(number))
    }

    pub fn previous(&self, number: usize) -> Option<Pages> {
        (0..number).rev().find_map(|number| self.pages(number))
    }

    fn pages(&self, number: usize) -> Option<Pages> {
        let section = match &self.book.content {
            formats::Content::Text(text) => text.section(number).ok()?,
            formats::Content::Pages(pages) => return Some(self.own_pages(pages.count())),
        };
        let pages = Setting::new(self).pages(&section);
        (!pages.is_empty()).then_some(Pages {
            section,
            pages,
            style: self.style,
        })
    }

    /// Lays out blocks on a single page, which is as high as they need.
    pub fn sheet(&self, blocks: Vec<Block>, width: Pixels) -> Option<Pages> {
        let mut typesetter = self.clone();
        typesetter.style.page = size(width, px(1e6));
        let mut section = Section::default();
        section.blocks = blocks;
        section
            .blocks
            .iter_mut()
            .for_each(|it| it.page_break = false);
        let mut pages = Setting::new(&typesetter).pages(&section);
        pages.truncate(1);
        (!pages.is_empty()).then_some(Pages {
            section,
            pages,
            style: typesetter.style,
        })
    }

    fn own_pages(&self, count: usize) -> Pages {
        let mut section = Section::default();
        section.blocks = vec![Block::default(); count];
        let page = |block| Piece {
            block,
            range: 0..0,
            bounds: Bounds::new(Point::default(), self.style.page),
            content: Content::Page,
        };
        Pages {
            section,
            pages: (0..count).map(|number| vec![page(number)]).collect(),
            style: self.style,
        }
    }
}

/// Lines of one section are made with this, because it must stay on its thread.
struct Setting<'a> {
    typesetter: &'a Typesetter,
    text_system: WindowTextSystem,
    size: f32,
    typeface: Font,
    monospaced: Font,
}

impl<'a> Setting<'a> {
    fn new(typesetter: &'a Typesetter) -> Self {
        let text_system = &typesetter.text_system;
        let fallbacks = Some(fallbacks(&typesetter.book.language));
        let look = typesetter.style.look;
        let typeface = Font {
            fallbacks,
            ..font(TYPEFACES[look.typeface])
        };
        let is_installed = |name: &&&str| {
            let found =
                text_system.get_font_for_id(text_system.resolve_font(&font(**name)));
            found.is_some_and(|found| found.family == **name)
        };
        let monospaced = MONOSPACED.iter().find(is_installed);
        Self {
            typesetter,
            text_system: WindowTextSystem::new(text_system.clone()),
            size: look.size,
            monospaced: monospaced.map_or(typeface.clone(), |name| font(*name)),
            typeface,
        }
    }

    fn pages(&self, section: &Section) -> Vec<Vec<Piece>> {
        let page = self.typesetter.style.page;
        let mut pages = Vec::<Vec<Piece>>::new();
        let mut y = f32::INFINITY;
        let mut previous = None::<&Block>;
        for (number, block) in section.blocks.iter().enumerate() {
            let rows = self.rows(number, block, previous);
            let line = self.line_height(&Kind::Paragraph);
            let is_heading = matches!(block.kind, Kind::Heading(_));
            let height = rows.iter().map(|row| row.height).sum::<f32>();
            // A heading stays with the first lines after it.
            let needed = if is_heading { height + 3.0 * line } else { 0.0 };
            if block.page_break {
                y = f32::INFINITY;
            }

            let mut gap = previous.map_or(0.0, |it| self.gap(it, block));
            for row in rows {
                let bottom = y + gap + row.height.max(needed);
                if bottom > f32::from(page.height) + 0.5 {
                    // Chapters start a little lower.
                    let is_chapter = is_heading && (pages.is_empty() || block.page_break);
                    y = if is_chapter { 2.0 * line } else { 0.0 };
                    gap = 0.0;
                    pages.push(Vec::new());
                }
                y += gap;
                gap = 0.0;
                let pieces = row.pieces.into_iter().map(|mut piece| {
                    piece.bounds.origin.y += px(y);
                    piece
                });
                if let Some(page) = pages.last_mut() {
                    page.extend(pieces);
                }
                y += row.height;
            }
            previous = Some(block);
        }

        pages.retain(|page| !page.is_empty());
        if let [page_with_picture] = &mut pages[..]
            && let [picture] = &mut page_with_picture[..]
            && matches!(picture.content, Content::Picture(_))
        {
            picture.bounds.origin.y = (page.height - picture.bounds.size.height) / 2.0;
        }
        pages
    }

    /// The space between two blocks.
    fn gap(&self, above: &Block, block: &Block) -> f32 {
        let em = match (&above.kind, &block.kind) {
            (Kind::Heading(_), Kind::Heading(_)) => 0.4,
            (_, Kind::Heading(_)) => 2.0,
            (Kind::Heading(_), _) => 1.2,
            (Kind::Entry(_), Kind::Entry(_)) | (Kind::Row, Kind::Row) => 0.3,
            (Kind::Paragraph, Kind::Paragraph) | (Kind::Quote, Kind::Quote)
                if above.align == block.align && above.depth == block.depth =>
            {
                0.0
            }
            _ => 0.9,
        };
        em * self.size
    }

    fn line_height(&self, kind: &Kind) -> f32 {
        let spacing = SPACINGS[self.typesetter.style.look.spacing];
        match kind {
            Kind::Heading(level) => self.size * heading(*level) * HEADING_SPACING,
            _ => (self.size * spacing).round(),
        }
    }

    fn rows(&self, number: usize, block: &Block, previous: Option<&Block>) -> Vec<Row> {
        let width = f32::from(self.typesetter.style.page.width);
        let direction = get_base_direction_full(block.text.as_str());
        let right_to_left = block.right_to_left.unwrap_or(direction == Direction::Rtl);
        let is_quote = block.kind == Kind::Quote;
        let inset = 1.6 * self.size * block.depth.min(5) as f32;
        let inset = if is_quote {
            inset.max(1.6 * self.size)
        } else {
            inset
        };

        // Only paragraphs that follow another one are indented, as in printed books.
        let follows = previous.is_some_and(|previous| {
            previous.kind == block.kind && previous.align == Align::Start
        });
        let is_indented = follows
            && [Kind::Paragraph, Kind::Quote].contains(&block.kind)
            && block.align == Align::Start
            && block.depth == 0
            && !block.text.starts_with('\u{3000}');
        let column = Column {
            left: if right_to_left && !is_quote {
                0.0
            } else {
                inset
            },
            width: width - inset * if is_quote { 2.0 } else { 1.0 },
            indent: if is_indented { 1.5 * self.size } else { 0.0 },
            right_to_left,
        };
        match &block.kind {
            Kind::Image { path, description } => {
                let picture = self.picture(number, path, description, width);
                picture.into_iter().collect()
            }
            Kind::Line => vec![self.rule(number, width)],
            Kind::Row => self.cells(number, block, column),
            Kind::Entry(place) => {
                let mut rows = self.lines(number, block, 0..block.text.len(), column);
                if let Some(first) = rows.first_mut() {
                    first.pieces.push(self.marker(number, *place, column));
                }
                rows
            }
            _ => self.lines(number, block, 0..block.text.len(), column),
        }
    }

    fn picture(
        &self,
        block: usize,
        path: &str,
        description: &str,
        width: f32,
    ) -> Option<Row> {
        let page = self.typesetter.style.page;
        let bytes = text_of(&self.typesetter.book)?.image(path);
        let natural =
            bytes.and_then(|it| covers::natural_size(&it, &self.typesetter.svg));
        let Ok(natural) = natural else {
            let mut text = Block::default();
            text.text = description.into();
            text.align = Align::Center;
            let mut lines = self.rows(block, &text, None);
            let has_one_line = lines.len() == 1 && !description.is_empty();
            let mut row = lines.pop().filter(|_| has_one_line)?;
            row.pieces.iter_mut().for_each(|piece| piece.range = 0..0);
            return Some(row);
        };

        let scale = (width / natural.width)
            .min(f32::from(page.height) / natural.height)
            .min(1.0);
        let bounds = Bounds::new(
            point(px((width - natural.width * scale) / 2.0), px(0.0)),
            natural.map(|side| px(side * scale)),
        );
        Some(Row {
            height: natural.height * scale,
            pieces: vec![Piece {
                block,
                range: 0..0,
                bounds,
                content: Content::Picture(path.into()),
            }],
        })
    }

    fn rule(&self, block: usize, width: f32) -> Row {
        let height = self.line_height(&Kind::Paragraph);
        let length = 5.0 * self.size;
        let left = (width - length) / 2.0;
        let top = point(px(left), px(height / 2.0));
        Row {
            height,
            pieces: vec![Piece {
                block,
                range: 0..0,
                bounds: Bounds::new(top, size(px(length), px(1.0))),
                content: Content::Rule,
            }],
        }
    }

    /// The cells of a table row, all equally wide.
    fn cells(&self, number: usize, block: &Block, column: Column) -> Vec<Row> {
        let gap = self.size;
        let count = block.text.split('\t').count() as f32;
        let width = ((column.width + gap) / count - gap).max(2.0 * self.size);
        let mut rows = Vec::<Row>::new();
        let mut start = 0;
        for (place, cell) in block.text.split('\t').enumerate() {
            let range = start..start + cell.len();
            start = range.end + 1;
            let step = place as f32 * (width + gap);
            let left = match column.right_to_left {
                true => column.left + column.width - width - step,
                false => column.left + step,
            };
            let lines = self.lines(
                number,
                block,
                range,
                Column {
                    left,
                    width,
                    ..column
                },
            );
            for (line, row) in lines.into_iter().enumerate() {
                match rows.get_mut(line) {
                    Some(known) => known.pieces.extend(row.pieces),
                    None => rows.push(row),
                }
            }
        }
        rows
    }

    fn marker(&self, block: usize, place: Option<usize>, column: Column) -> Piece {
        let text = place.map_or("•".into(), |place| format!("{place}."));
        let text = match column.right_to_left {
            true => format!("{RIGHT_TO_LEFT_MARK}{text}{RIGHT_TO_LEFT_MARK}"),
            false => text,
        };
        let run = self.run(text.len(), self.typeface.clone(), false);
        let line = self
            .text_system
            .shape_line(text.into(), px(self.size), &[run], None);
        let gap = px(0.5 * self.size);
        let left = match column.right_to_left {
            true => px(column.left + column.width) + gap,
            false => px(column.left) - gap - line.width(),
        };
        let height = self.line_height(&Kind::Paragraph);
        let (top, added) = (self.top_of(&line, height, 0.0), 0);
        Piece {
            block,
            range: 0..0,
            bounds: Bounds::new(point(left, px(0.0)), size(line.width(), px(height))),
            content: Content::Text { line, top, added },
        }
    }

    fn lines(
        &self,
        number: usize,
        block: &Block,
        range: Range<usize>,
        column: Column,
    ) -> Vec<Row> {
        let mut rows = Vec::new();
        let mut start = range.start;
        for text in block.text[range].split('\n') {
            let indent = if rows.is_empty() { column.indent } else { 0.0 };
            let ends = self.ends(block, start..start + text.len());
            let is_inside_ruby = |byte: usize| {
                let mut spans = block.spans.iter();
                spans.any(|it| it.style == Style::Ruby && it.range.contains(&byte))
            };
            let breaks: Vec<_> = linebreaks(text)
                .map(|(end, _)| end)
                .filter(|end| !is_inside_ruby(start + end))
                .collect();
            let lines = break_lines(text, &breaks, &ends, column.width, indent);
            for (place, line) in lines.into_iter().enumerate() {
                let indent = if place == 0 { indent } else { 0.0 };
                let line = start + line.start..start + line.end;
                rows.push(self.line(number, block, line, Column { indent, ..column }));
            }
            start += text.len() + 1;
        }
        rows
    }

    /// How wide the text is before each byte, if it were one line.
    fn ends(&self, block: &Block, range: Range<usize>) -> Vec<f32> {
        let mut widths = vec![0.0; range.len() + 1];
        for fragment in self.fragments(block, range.clone()) {
            if fragment.is_ruby {
                continue;
            }
            let text = block.text[fragment.range.clone()].to_owned();
            let line = self.text_system.layout_line(
                text,
                px(fragment.size),
                &fragment.runs,
                None,
            );
            let first = fragment.range.start - range.start;
            let glyphs = line.runs.iter().flat_map(|run| run.glyphs.iter());
            let mut glyphs = glyphs.peekable();
            while let Some(glyph) = glyphs.next() {
                let end = glyphs.peek().map_or(line.width, |next| next.position.x);
                // The width counts for all that comes after the glyph.
                widths[first + glyph.index + 1] += f32::from(end - glyph.position.x);
            }
        }
        let mut end = 0.0;
        for width in &mut widths {
            end += *width;
            *width = end;
        }
        widths
    }

    fn line(
        &self,
        number: usize,
        block: &Block,
        range: Range<usize>,
        column: Column,
    ) -> Row {
        let height = self.line_height(&block.kind);
        let shown = block.text[range.clone()].trim_end();
        let shown = range.start..range.start + shown.len();
        let added = if column.right_to_left {
            RIGHT_TO_LEFT_MARK
        } else {
            ""
        };
        let shape = |mut fragment: Fragment| {
            let text = &block.text[fragment.range.clone()];
            let is_split = fragment.range.end == shown.end && text.ends_with(SOFT_HYPHEN);
            let hyphen = if is_split { "-" } else { "" };
            if let Some(first) = fragment.runs.first_mut() {
                first.len += added.len();
            }
            if let Some(last) = fragment.runs.last_mut() {
                last.len += hyphen.len();
            }
            let line = self.text_system.shape_line(
                format!("{added}{text}{hyphen}").into(),
                px(fragment.size),
                &fragment.runs,
                None,
            );
            (fragment, line)
        };
        let fragments = self.fragments(block, shown.clone()).into_iter();
        let mut fragments: Vec<_> = fragments.map(shape).collect();
        let widths = fragments.iter().filter(|(it, _)| !it.is_ruby);
        let width = widths.map(|(_, line)| f32::from(line.width())).sum::<f32>();

        let free = (column.width - column.indent - width).max(0.0);
        let to_left = match block.align {
            Align::Center => free / 2.0,
            Align::Left => 0.0,
            Align::Right => free,
            Align::Start if column.right_to_left => free,
            Align::Start => 0.0,
        };
        let indent = if column.right_to_left {
            0.0
        } else {
            column.indent
        };
        let mut x = column.left + indent + to_left;
        if column.right_to_left {
            fragments.reverse();
        }

        let base = f32::from(self.main_baseline(block, height));
        let mut pieces = Vec::<Piece>::new();
        for (fragment, line) in fragments {
            if fragment.is_ruby {
                pieces.extend(self.ruby(number, block, &fragment, line, &pieces, base));
                continue;
            }
            let top = px(base - fragment.raised) - baseline(&line, height);
            let area = size(line.width(), px(height));
            let bounds = Bounds::new(point(px(x), px(0.0)), area);
            x += f32::from(line.width());
            pieces.push(Piece {
                block: number,
                range: fragment.range,
                bounds,
                content: Content::Text {
                    line,
                    top,
                    added: added.len(),
                },
            });
        }
        // Also what is not shown at the end belongs to the line.
        let last = pieces.iter_mut().max_by_key(|piece| piece.range.end);
        if let Some(last) = last {
            last.range.end = range.end;
        }
        Row { height, pieces }
    }

    /// Puts small text over the characters it explains, which are those right before it.
    fn ruby(
        &self,
        block: usize,
        source: &Block,
        fragment: &Fragment,
        line: ShapedLine,
        before: &[Piece],
        base: f32,
    ) -> Option<Piece> {
        let below = before.iter().rev().find(|it| it.is_text())?;
        let text = &source.text[below.range.clone()];
        let explained = text
            .char_indices()
            .rev()
            .take_while(|(_, letter)| is_ideograph(*letter))
            .last();
        let explained = explained.or(text.char_indices().next_back());
        let start = below.range.start + explained.map_or(0, |(start, _)| start);
        let area = below.boxes(&(start..below.range.end)).into_iter().next()?;
        let middle = (area.start + area.end) / 2.0;
        let left = (middle - line.width() / 2.0).max(px(0.0));
        let top = px(base - fragment.raised) - baseline(&line, 0.0);
        Some(Piece {
            block,
            range: fragment.range.clone(),
            bounds: Bounds::new(point(left, px(0.0)), size(line.width(), px(0.0))),
            content: Content::Ruby { line, top },
        })
    }

    fn main_baseline(&self, block: &Block, height: f32) -> Pixels {
        let (font, size) = self.main_font(block);
        let font = self.text_system.resolve_font(&font);
        self.text_system.baseline_offset(font, px(size), px(height))
    }

    fn top_of(&self, line: &ShapedLine, height: f32, raised: f32) -> Pixels {
        let font = self.text_system.resolve_font(&self.typeface);
        let size = px(self.size);
        let base = self.text_system.baseline_offset(font, size, px(height));
        base - px(raised) - baseline(line, height)
    }

    fn main_font(&self, block: &Block) -> (Font, f32) {
        match block.kind {
            Kind::Heading(level) => {
                let serif = Font {
                    family: SERIF.into(),
                    ..self.typeface.clone()
                };
                (serif, self.size * heading(level))
            }
            _ => (self.typeface.clone(), self.size),
        }
    }

    fn run(&self, len: usize, font: Font, is_link: bool) -> TextRun {
        let theme = self.typesetter.style.theme;
        TextRun {
            len,
            font,
            color: if is_link { theme.accent } else { theme.text }.into(),
            background_color: None,
            underline: is_link.then(|| UnderlineStyle {
                thickness: px(1.0),
                color: Some(theme.accent.alpha(0.35).into()),
                wavy: false,
            }),
            strikethrough: None,
        }
    }

    fn fragments(&self, block: &Block, range: Range<usize>) -> Vec<Fragment> {
        let spans = block.spans.iter();
        let ends = spans.flat_map(|span| [span.range.start, span.range.end]);
        let mut ends: Vec<_> = ends.filter(|end| range.contains(end)).collect();
        ends.extend([range.start, range.end]);
        ends.sort_unstable();
        ends.dedup();

        let is_heading = matches!(block.kind, Kind::Heading(_));
        let mut fragments = Vec::<Fragment>::new();
        for ends in ends.windows(2) {
            let (start, end) = (ends[0], ends[1]);
            let (mut font, normal) = self.main_font(block);
            let (mut size, mut raised) = (normal, 0.0);
            let (mut is_link, mut is_ruby) = (false, false);
            let styles = block.spans.iter();
            for span in styles.filter(|span| span.range.contains(&start)) {
                match &span.style {
                    // There is no bold Fraunces.
                    Style::Bold if is_heading => {}
                    Style::Bold => font.weight = FontWeight::BOLD,
                    Style::Italic => font.style = FontStyle::Italic,
                    Style::Code => {
                        font = Font {
                            weight: font.weight,
                            ..self.monospaced.clone()
                        };
                        size = normal * 0.88;
                    }
                    Style::Small => size = normal * 0.85,
                    Style::Raised => (size, raised) = (normal * 0.7, normal * 0.36),
                    Style::Lowered => (size, raised) = (normal * 0.7, normal * -0.14),
                    Style::Ruby => {
                        (size, raised) = (normal * 0.5, normal * 0.92);
                        is_ruby = true;
                    }
                    Style::Link(_) => is_link = true,
                }
            }

            let run = self.run(end - start, font, is_link);
            match fragments.last_mut() {
                Some(last)
                    if (last.size, last.raised, last.is_ruby)
                        == (size, raised, is_ruby) =>
                {
                    last.range.end = end;
                    last.runs.push(run);
                }
                _ => fragments.push(Fragment {
                    range: start..end,
                    runs: vec![run],
                    size,
                    raised,
                    is_ruby,
                }),
            }
        }
        fragments
    }
}

/// Where to draw a line so that its letters stand on the top edge.
fn baseline(line: &ShapedLine, height: f32) -> Pixels {
    (px(height) - line.ascent - line.descent) / 2.0 + line.ascent
}

fn heading(level: u8) -> f32 {
    HEADINGS[usize::from(level).clamp(1, HEADINGS.len()) - 1]
}

fn is_ideograph(letter: char) -> bool {
    matches!(letter, '\u{3400}'..='\u{9fff}' | '\u{f900}'..='\u{faff}'
        | '\u{20000}'..='\u{3ffff}' | '々' | '〆' | 'ヶ')
}

/// Fonts for what the chosen one does not have, in the style of a book.
fn fallbacks(language: &str) -> FontFallbacks {
    let arabic = ["Noto Naskh Arabic", "Amiri", "Sakkal Majalla", "Geeza Pro"];
    let own = match language.get(..2).unwrap_or_default() {
        "ja" => [
            "Noto Serif CJK JP",
            "Noto Serif JP",
            "Yu Mincho",
            "Hiragino Mincho ProN",
        ],
        "zh" => ["Noto Serif CJK SC", "Noto Serif SC", "SimSun", "Songti SC"],
        "ko" => [
            "Noto Serif CJK KR",
            "Noto Serif KR",
            "Batang",
            "AppleMyungjo",
        ],
        _ => ["Noto Serif", "Georgia", "Cambria", "DejaVu Serif"],
    };
    let names = own.into_iter().chain(arabic).map(str::to_owned);
    FontFallbacks::from_fonts(names.collect())
}

/// Fills one line after the other. `ends` has the width of the text before each byte.
fn break_lines(
    text: &str,
    breaks: &[usize],
    ends: &[f32],
    width: f32,
    indent: f32,
) -> Vec<Range<usize>> {
    let mut lines = Vec::<Range<usize>>::new();
    let fits = |start: usize, end: usize, is_first: bool| {
        // Spaces at the end can be outside.
        let end = start + text[start..end].trim_end().len();
        let free = if is_first { width - indent } else { width };
        ends[end] - ends[start] <= free + 0.01
    };

    let (mut start, mut last) = (0, 0);
    for &end in breaks {
        if last > start && !fits(start, end, lines.is_empty()) {
            lines.push(start..last);
            start = last;
        }
        // A word that is wider than the page is cut between two letters.
        while !fits(start, end, lines.is_empty()) {
            let letters = text[start..end].grapheme_indices(true).skip(1);
            let mut cuts = letters.map(|(cut, _)| start + cut).peekable();
            let Some(mut cut) = cuts.next() else {
                break;
            };
            while let Some(next) = cuts.next_if(|it| fits(start, *it, lines.is_empty())) {
                cut = next;
            }
            lines.push(start..cut);
            start = cut;
        }
        last = end;
    }
    if start < text.len() || lines.is_empty() {
        lines.push(start..text.len());
    }
    lines
}

impl Piece {
    pub fn is_text(&self) -> bool {
        matches!(self.content, Content::Text { .. }) && !self.range.is_empty()
    }

    /// Each letter with where it is on the page. Letters that are drawn as one are one.
    fn letters(&self) -> Vec<(usize, Range<Pixels>)> {
        let Content::Text { line, added, .. } = &self.content else {
            return Vec::new();
        };
        let glyphs = line.runs.iter().flat_map(|run| run.glyphs.iter());
        let mut glyphs = glyphs.peekable();
        let mut letters = Vec::new();
        while let Some(glyph) = glyphs.next() {
            let end = glyphs.peek().map_or(line.width(), |next| next.position.x);
            let left = self.bounds.left();
            let area = left + glyph.position.x..left + end;
            if let Some(byte) = glyph.index.checked_sub(*added) {
                letters.push((self.range.start + byte, area));
            }
        }
        letters
    }

    /// Where a part of the text is. In mixed directions it can be in more than one place.
    pub fn boxes(&self, range: &Range<usize>) -> Vec<Range<Pixels>> {
        let mut boxes = Vec::<Range<Pixels>>::new();
        for (byte, area) in self.letters() {
            if !range.contains(&byte) {
                continue;
            }
            match boxes.last_mut() {
                Some(last) if area.start - last.end < px(0.5) => last.end = area.end,
                _ => boxes.push(area),
            }
        }
        boxes
    }

    fn byte_at(&self, x: Pixels) -> usize {
        let distance =
            |area: &Range<Pixels>| f32::from((area.start - x).max(x - area.end));
        let letters = self.letters().into_iter();
        let nearest = letters
            .min_by(|(_, one), (_, other)| distance(one).total_cmp(&distance(other)));
        nearest.map_or(self.range.start, |(byte, _)| byte)
    }
}

impl Pages {
    pub fn start_of(&self, page: usize) -> Spot {
        let pieces = self.pages[page].iter();
        let starts = pieces.map(|piece| (piece.block, piece.range.start));
        starts.min().unwrap_or_default()
    }

    /// From the first letter of pages to the one after them.
    pub fn spots(&self, pages: &Range<usize>) -> Range<Spot> {
        let end = match pages.end < self.pages.len() {
            true => self.start_of(pages.end),
            false => (usize::MAX, 0),
        };
        self.start_of(pages.start)..end
    }

    /// The page that shows a place.
    pub fn page_of(&self, spot: Spot) -> usize {
        let mut pages = 1..self.pages.len();
        let next = pages.position(|page| self.start_of(page) > spot);
        next.unwrap_or(self.pages.len() - 1)
    }

    /// The text nearest to a point on a page.
    pub fn spot_at(&self, page: usize, point: Point<Pixels>) -> Option<Spot> {
        let distance = |piece: &&Piece| {
            let Bounds { origin, size } = piece.bounds;
            let beside = (origin.x - point.x).max(point.x - origin.x - size.width);
            let above = (origin.y - point.y).max(point.y - origin.y - size.height);
            // The line is more important than what is beside it.
            f32::from(above.max(px(0.0))) * 1000.0 + f32::from(beside.max(px(0.0)))
        };
        let pieces = self.pages.get(page)?.iter().filter(|piece| piece.is_text());
        let nearest =
            pieces.min_by(|one, other| distance(one).total_cmp(&distance(other)))?;
        Some((nearest.block, nearest.byte_at(point.x)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::load_book_fonts;

    const WIDTH: f32 = 300.0;

    fn typesetter(text: &str, width: f32) -> Typesetter {
        let platform = gpui_platform::current_text_system();
        let text_system = Arc::new(TextSystem::new(platform));
        load_book_fonts(&text_system);
        let book = formats::open(text.into(), "book.txt").unwrap();
        Typesetter {
            book: Arc::new(book),
            svg: SvgRenderer::new(Arc::new(()), text_system.clone()),
            text_system,
            style: PageStyle {
                look: Look::default(),
                theme: Colors::Light.theme(),
                page: size(px(width), px(200.0)),
                top: px(0.0),
                columns: 1,
                gutter: px(0.0),
                shape: None,
            },
        }
    }

    /// The text of each line with the piece that shows it.
    fn lines(pages: &Pages) -> Vec<(&str, &Piece)> {
        let pieces = pages.pages.iter().flatten().filter(|it| it.is_text());
        let blocks = &pages.section.blocks;
        let line = |it: &Piece| &blocks[it.block].text[it.range.clone()];
        pieces.map(|piece| (line(piece), piece)).collect()
    }

    fn assert_complete(pages: &Pages, text: &str) {
        let lines = lines(pages);
        assert!(lines.len() > 3);
        assert_eq!(
            lines.iter().map(|(line, _)| *line).collect::<String>(),
            text
        );
        for (line, piece) in lines {
            // Spaces between scripts are not equally wide in all lines.
            assert!(piece.bounds.left() >= px(-2.0), "{line}");
            assert!(piece.bounds.right() <= px(WIDTH + 2.0), "{line}");
            assert!(piece.bounds.bottom() <= px(200.5), "{line}");
        }
    }

    #[test]
    fn breaks_german_between_words_and_only_too_long_ones_inside() {
        let words = "Als Gregor Samsa eines Morgens aus unruhigen Träumen erwachte, ";
        let text = format!("{}{}", words.repeat(9), "ü".repeat(90));
        let pages = typesetter(&text, WIDTH).next(0).unwrap();

        assert_complete(&pages, &text);
        let lines = lines(&pages);
        let mut before_long = lines.iter().take_while(|(line, _)| !line.contains("üü"));
        assert!(before_long.all(|(line, _)| line.ends_with(' ')));
        assert!(pages.pages.len() > 1);
    }

    #[test]
    fn puts_arabic_with_numbers_and_latin_on_the_right() {
        let text = "كتب Kafka هذه القصة في عام 1915 ثم نشرها في مدينة لايبزغ. ".repeat(6);
        let text = text.trim_end();
        let pages = typesetter(text, WIDTH).next(0).unwrap();

        assert_complete(&pages, text);
        for (line, piece) in lines(&pages) {
            assert!((piece.bounds.right() - px(WIDTH)).abs() < px(2.0), "{line}");
            let start = piece.range.start;
            let first = &piece.boxes(&(start..start + 1))[0];
            assert!(first.end > px(WIDTH / 2.0), "{line} starts on the right");
        }
    }

    #[test]
    fn breaks_japanese_between_letters_but_not_before_a_full_stop() {
        let text =
            "ある日の暮方の事である。一人の下人が、羅生門の下で雨やみを待っていた。";
        let text = text.repeat(5);
        let pages = typesetter(&text, WIDTH).next(0).unwrap();

        assert_complete(&pages, &text);
        for (line, _) in lines(&pages) {
            assert!(!line.starts_with(['。', '、']), "{line}");
        }
    }

    #[test]
    fn finds_the_same_place_on_pages_of_another_size() {
        let text = "Someone must have slandered Josef K., for one morning. ".repeat(60);
        let wide = typesetter(&text, 600.0).next(0).unwrap();
        let narrow = typesetter(&text, WIDTH).next(0).unwrap();
        for page in 0..wide.pages.len() {
            let (block, byte) = wide.start_of(page);
            let page = narrow.page_of((block, byte));
            let mut pieces = narrow.pages[page].iter();
            assert!(pieces.any(|it| it.block == block && it.range.contains(&byte)));
        }
    }
}
