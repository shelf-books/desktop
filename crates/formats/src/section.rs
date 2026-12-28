// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use crate::Place;
use crate::css::{self, Names, Rule};
use crate::markup::{self, Element, Node, resolve, target};
use anyhow::Result;
use std::{collections::HashSet, mem::take, ops::Range, sync::Arc};

const MAX_STYLESHEETS: usize = 50;
/// How many bytes of counted characters a part of a book that is one file has at least.
const SECTION_LENGTH: usize = 40_000;
/// A part without headings can be longer by this factor.
const LONGEST_SECTION: usize = 4;

const BLOCKS: &str = "\
    address article aside blockquote body caption center dd details div dl dt \
    fieldset figcaption figure footer form h1 h2 h3 h4 h5 h6 header hr html image \
    img legend li main menu nav ol p pre section summary table tbody td tfoot th \
    thead tr";
const NEVER_SHOWN: &str = "\
    annotation audio datalist desc head metadata rp template title video";

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Kind {
    #[default]
    Paragraph,
    Heading(u8),
    /// The first block of a list entry, with its number in a numbered list.
    Entry(Option<usize>),
    Quote,
    /// Cells are separated by tabs, paragraphs inside a cell by line feeds.
    Row,
    Image {
        path: String,
        description: String,
    },
    Line,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Style {
    Bold,
    Italic,
    Code,
    Small,
    Raised,
    Lowered,
    /// How to pronounce the text before it.
    Ruby,
    /// An address on the internet, or a target for `Text::follow`.
    Link(Arc<str>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Span {
    pub range: Range<usize>,
    pub style: Style,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Align {
    #[default]
    Start,
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug, Default)]
pub struct Block {
    pub kind: Kind,
    pub text: String,
    pub spans: Vec<Span>,
    pub align: Align,
    /// None if the book does not say it.
    pub right_to_left: Option<bool>,
    /// How many lists it is in.
    pub depth: usize,
    pub page_break: bool,
    pub(crate) ids: Vec<String>,
    /// The ids of the elements that end with it.
    pub(crate) ends: Vec<String>,
}

/// Where a piece of shown text is among the counted characters. Hidden text has none.
#[derive(Clone, Debug)]
struct Run {
    block: usize,
    byte: usize,
    counted: Range<usize>,
}

#[derive(Clone, Debug, Default)]
pub struct Section {
    pub number: usize,
    pub blocks: Vec<Block>,
    /// The counted characters of the whole file, which can have more sections than this.
    pub(crate) counted: Arc<str>,
    runs: Vec<Run>,
}

impl Section {
    /// How many bytes of `counted` come before a place.
    pub(crate) fn counted_before(&self, block: usize, byte: usize) -> usize {
        let next = self
            .runs
            .partition_point(|run| (run.block, run.byte) <= (block, byte));
        let Some(run) = next.checked_sub(1).map(|last| &self.runs[last]) else {
            return self.runs.first().map_or(0, |run| run.counted.start);
        };

        let text = &self.blocks[run.block].text;
        let end = if run.block == block { byte } else { text.len() };
        let length = counted(&text[run.byte..end])
            .map(char::len_utf8)
            .sum::<usize>();
        run.counted.end.min(run.counted.start + length)
    }

    /// The first shown character at or after a byte of `counted`.
    pub(crate) fn place_of(&self, target: usize) -> Option<Place> {
        let next = self.runs.partition_point(|run| run.counted.end <= target);
        let run = self.runs.get(next)?;
        let mut left = target.saturating_sub(run.counted.start);
        let text = &self.blocks[run.block].text[run.byte..];
        let (byte, _) =
            text.char_indices()
                .filter(|(_, it)| counts(*it))
                .find(|(_, it)| {
                    let is_found = left == 0;
                    left = left.saturating_sub(it.len_utf8());
                    is_found
                })?;
        Some(Place {
            section: self.number,
            block: run.block,
            byte: run.byte + byte,
        })
    }

    /// The first picture or line after all text, else the end of the last block.
    pub(crate) fn end(&self) -> Place {
        let after = self
            .runs
            .iter()
            .find(|run| run.counted.start >= self.counted.len());
        let last = self.blocks.len().saturating_sub(1);
        let length = self.blocks.last().map_or(0, |block| block.text.len());
        let (block, byte) = after.map_or((last, length), |run| (run.block, run.byte));
        Place {
            section: self.number,
            block,
            byte,
        }
    }
}

fn is_one_of(name: &str, names: &str) -> bool {
    names.split(' ').any(|it| it == name)
}

fn counted(text: &str) -> impl Iterator<Item = char> {
    text.chars().filter(|character| counts(*character))
}

fn counts(character: char) -> bool {
    !matches!(
        character,
        '\u{9}'..='\u{d}' | '\u{20}' | '\u{85}' | '\u{a0}' | '\u{ad}' | '\u{1680}'
            | '\u{2000}'..='\u{200b}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}'
            | '\u{2060}' | '\u{3000}' | '\u{feff}'
    )
}

#[derive(Clone, Default)]
struct Look {
    kind: Kind,
    styles: Vec<Style>,
    align: Align,
    right_to_left: Option<bool>,
    depth: usize,
    is_hidden: bool,
    keeps_spaces: bool,
    is_block: bool,
    breaks_before: bool,
    breaks_after: bool,
}

impl Look {
    /// The look of an element without CSS, inside of one that looks like `self`.
    fn inside(&self, element: &Element, base: &str) -> Self {
        let name = element.name.as_str();
        let mut look = Self {
            is_block: is_one_of(name, BLOCKS),
            is_hidden: is_one_of(name, NEVER_SHOWN) || element.get("hidden").is_some(),
            breaks_before: false,
            breaks_after: false,
            ..self.clone()
        };

        let style = match name {
            "b" | "strong" | "th" => Some(Style::Bold),
            "i" | "em" | "cite" | "dfn" | "var" => Some(Style::Italic),
            "code" | "kbd" | "samp" | "tt" | "pre" => Some(Style::Code),
            "small" => Some(Style::Small),
            "sup" => Some(Style::Raised),
            "sub" => Some(Style::Lowered),
            "rt" => Some(Style::Ruby),
            "a" => element
                .get("href")
                .map(|link| Style::Link(target(base, link).into())),
            _ => None,
        };
        if let Some(style) = style {
            look.set(style, true);
        }

        look.keeps_spaces |= name == "pre";
        look.depth += usize::from(["ul", "ol", "menu", "dd"].contains(&name));
        if name == "center" {
            look.align = Align::Center;
        }
        if let Some(align) = element.get("align").filter(|_| look.is_block) {
            look.apply("text-align", &align.to_lowercase());
        }
        if let Some(direction) = element.get("dir") {
            look.apply("direction", &direction.to_lowercase());
        }
        look
    }

    fn set(&mut self, style: Style, is_on: bool) {
        self.styles.retain(|it| *it != style);
        if is_on {
            self.styles.push(style);
        }
    }

    fn apply(&mut self, property: &str, value: &str) {
        let breaks =
            ["always", "page", "left", "right", "recto", "verso"].contains(&value);
        match (property, value) {
            ("font-weight", _) => {
                let is_heavy = value.parse().is_ok_and(|weight: u16| weight >= 600);
                self.set(Style::Bold, is_heavy || value.starts_with("bold"));
            }
            ("font-style", _) => self.set(Style::Italic, value != "normal"),
            ("vertical-align", "super") => self.set(Style::Raised, true),
            ("vertical-align", "sub") => self.set(Style::Lowered, true),
            ("text-align", "center") => self.align = Align::Center,
            ("text-align", "left") => self.align = Align::Left,
            ("text-align", "right") => self.align = Align::Right,
            ("text-align", _) => self.align = Align::Start,
            ("direction", "rtl") => self.right_to_left = Some(true),
            ("direction", "ltr") => self.right_to_left = Some(false),
            ("visibility", "hidden") => self.is_hidden = true,
            ("display", _) => {
                self.is_hidden = value == "none";
                self.is_block = !value.starts_with("inline") && value != "contents";
            }
            ("break-before", _) => self.breaks_before = breaks,
            ("break-after", _) => self.breaks_after = breaks,
            _ => {}
        }
    }
}

struct Frame {
    names: Names,
    look: Look,
    /// Of the next entry in a numbered list, or of the next cell in a row.
    next: Option<usize>,
}

/// Collects blocks and counts characters.
#[derive(Default)]
pub(crate) struct Builder {
    blocks: Vec<Block>,
    counted: String,
    runs: Vec<Run>,
    frames: Vec<Frame>,
    rules: Vec<Rule>,
    text: String,
    spans: Vec<Span>,
    ids: Vec<String>,
    page_break: bool,
    parts: Vec<(Vec<Block>, Vec<Run>)>,
    is_whole: bool,
    /// Where the current part starts in `counted`.
    part_start: usize,
}

/// Reads one file of a book. `load` gives the text of the stylesheets it asks for.
pub(crate) fn read(
    source: &str,
    path: &str,
    number: usize,
    load: impl Fn(&str) -> Option<String>,
) -> Result<Section> {
    let mut builder = Builder::default();
    builder.read(source, path, load, |_, _| {})?;
    Ok(builder.finish(number).remove(0))
}

/// Reads a book that is one file. `prepare` turns its elements into those of HTML.
pub(crate) fn read_whole(
    source: &str,
    load: impl Fn(&str) -> Option<String>,
    prepare: impl Fn(&Builder, &mut Element),
) -> Result<Vec<Section>> {
    let mut builder = Builder::whole();
    builder.read(source, "", load, prepare)?;
    Ok(builder.finish(0))
}

impl Builder {
    /// For a book that is one file, which becomes many sections.
    pub fn whole() -> Self {
        Self {
            is_whole: true,
            ..Self::default()
        }
    }

    fn read(
        &mut self,
        source: &str,
        path: &str,
        load: impl Fn(&str) -> Option<String>,
        prepare: impl Fn(&Self, &mut Element),
    ) -> Result<()> {
        let mut stylesheets = HashSet::new();
        markup::read(source, |node| match node {
            Node::Open(mut element) => {
                prepare(self, &mut element);
                let link = element.get("href").unwrap_or_default();
                let is_new = element.name == "link"
                    && element.has("rel", "stylesheet")
                    && stylesheets.len() < MAX_STYLESHEETS
                    && stylesheets.insert(resolve(path, link));
                if is_new {
                    self.add_rules(&load(&resolve(path, link)).unwrap_or_default());
                }
                self.open(&element, path);
            }
            Node::Text(text) => self.text(text),
            Node::Close => self.close(),
        })
    }

    /// How many of the open elements have this name.
    pub fn count(&self, name: &str) -> usize {
        let names = self.frames.iter().map(|frame| &frame.names.tag);
        names.filter(|tag| *tag == name).count()
    }

    pub fn parent(&self) -> &str {
        self.frames.last().map_or("", |frame| &frame.names.tag)
    }

    pub fn image(&mut self, path: String, description: String) {
        self.push(Kind::Image { path, description }, String::new(), Vec::new());
    }

    /// Starts a new section of the same file.
    fn cut(&mut self) {
        self.flush();
        self.part_start = self.counted.len();
        self.parts
            .push((take(&mut self.blocks), take(&mut self.runs)));
    }

    /// Starts a new section if this one is long enough.
    pub fn cut_if_long(&mut self, is_good_place: bool) {
        let factor = if is_good_place { 1 } else { LONGEST_SECTION };
        let length = self.counted.len() - self.part_start;
        if self.is_whole && length > factor * SECTION_LENGTH {
            self.cut();
        }
    }

    /// All sections of the file, numbered from `first`. There is at least one.
    pub fn finish(mut self, first: usize) -> Vec<Section> {
        self.flush();
        if let Some(last) = self.blocks.last_mut() {
            last.ids.append(&mut self.ids);
        }
        self.cut();
        let counted: Arc<str> = self.counted.into();
        let parts = self.parts.into_iter().zip(first..);
        let section = |((blocks, runs), number)| Section {
            number,
            blocks,
            counted: counted.clone(),
            runs,
        };
        parts.map(section).collect()
    }

    fn look(&self) -> Look {
        self.frames
            .last()
            .map(|frame| frame.look.clone())
            .unwrap_or_default()
    }

    fn add_rules(&mut self, css: &str) {
        self.rules.extend(css::rules(css));
        self.rules.truncate(css::MAX_RULES);
        self.rules.sort_by_key(|rule| rule.weight);
    }

    pub fn open(&mut self, element: &Element, path: &str) {
        let name = element.name.as_str();
        let id = element
            .get("id")
            .or(element.get("name"))
            .unwrap_or_default();
        let class = element.get("class").unwrap_or_default();
        let names = Names {
            tag: name.into(),
            id: id.into(),
            classes: class.split_whitespace().map(Into::into).collect(),
        };

        let parent = self.look();
        let mut look = parent.inside(element, path);
        for rule in &self.rules {
            let ancestors = self.frames.iter().rev().map(|frame| &frame.names);
            if rule.applies(&names, ancestors) {
                rule.declarations
                    .iter()
                    .for_each(|(key, value)| look.apply(key, value));
            }
        }
        for (key, value) in css::declarations(element.get("style").unwrap_or_default()) {
            look.apply(&key, &value);
        }
        look.is_hidden |= parent.is_hidden;

        let is_picture = name == "img" || name == "image";
        let splits_row = is_picture || name == "tr" || name == "hr";
        if parent.kind == Kind::Row && !splits_row {
            self.continue_row(name, look.is_block);
        } else {
            if look.is_block || is_picture {
                self.flush();
                let is_chapter = look.breaks_before || ["h1", "h2", "h3"].contains(&name);
                self.cut_if_long(is_chapter);
            }
            look.kind = self.kind_of(name, parent.kind.clone());
        }

        self.page_break |= look.breaks_before;
        if !id.is_empty() {
            self.ids.push(id.into());
        }

        let next = match name {
            "ol" => Some(
                element
                    .get("start")
                    .and_then(|it| it.parse().ok())
                    .unwrap_or(1),
            ),
            "tr" => Some(0),
            _ => None,
        };
        let is_shown = !look.is_hidden;
        self.frames.push(Frame { names, look, next });

        match name {
            // Old books separate paragraphs only by empty lines.
            "br" if self.text.ends_with('\n') && parent.kind != Kind::Row => self.flush(),
            "br" if is_shown => self.line_feed(),
            "hr" if is_shown => self.push(Kind::Line, String::new(), Vec::new()),
            "img" | "image" if is_shown => {
                let source = element
                    .get("src")
                    .or(element.get("href"))
                    .unwrap_or_default();
                let description = element.get("alt").unwrap_or_default();
                self.image(resolve(path, source), description.into());
            }
            _ => {}
        }
    }

    pub fn close(&mut self) {
        let look = self.look();
        let is_row = self
            .frames
            .last()
            .is_some_and(|frame| frame.names.tag == "tr");
        if look.is_block && look.kind == Kind::Row && !is_row {
            self.end_line();
        } else if look.is_block {
            self.flush();
        }
        self.page_break |= look.breaks_after;
        let id = self.frames.pop().map(|frame| frame.names.id);
        let id = id.filter(|id| look.is_block && !id.is_empty());
        if let Some((id, last)) = id.zip(self.blocks.last_mut()) {
            last.ends.push(id);
        }
    }

    fn kind_of(&mut self, name: &str, parent: Kind) -> Kind {
        match name {
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                Kind::Heading(name.as_bytes()[1] - b'0')
            }
            "blockquote" => Kind::Quote,
            "tr" => Kind::Row,
            "li" => Kind::Entry(self.next_in(&["ol", "ul", "menu"])),
            _ => parent,
        }
    }

    fn next_in(&mut self, names: &[&str]) -> Option<usize> {
        let mut frames = self.frames.iter_mut().rev();
        let frame = frames.find(|frame| names.contains(&frame.names.tag.as_str()))?;
        let next = frame.next?;
        frame.next = next.checked_add(1);
        Some(next)
    }

    fn continue_row(&mut self, name: &str, is_block: bool) {
        let is_cell = name == "td" || name == "th";
        if is_cell && self.next_in(&["tr"]) > Some(0) {
            self.text
                .truncate(self.text.trim_end_matches([' ', '\n']).len());
            self.text.push('\t');
        } else if is_block && !is_cell {
            self.end_line();
        }
    }

    fn end_line(&mut self) {
        if !self.text.ends_with('\n') {
            self.line_feed();
        }
    }

    fn line_feed(&mut self) {
        if !self.text.is_empty() && !self.text.ends_with('\t') {
            if self.text.ends_with(' ') {
                self.text.pop();
            }
            self.text.push('\n');
        }
    }

    pub fn text(&mut self, text: &str) {
        match self.frames.last().map(|frame| frame.names.tag.as_str()) {
            Some("style") => return self.add_rules(text),
            Some("script") => return,
            _ if self.frames.iter().any(|frame| frame.names.tag == "head") => return,
            _ => {}
        }

        let before = self.counted.len();
        self.counted.extend(counted(text));
        let look = self.look();
        if look.is_hidden {
            return;
        }

        let start = self.text.len();
        if self.counted.len() > before {
            let counted = before..self.counted.len();
            self.runs.push(Run {
                block: self.blocks.len(),
                byte: start,
                counted,
            });
        }
        for character in text.chars() {
            if look.keeps_spaces || !character.is_ascii_whitespace() {
                self.text.push(character);
            } else if !self.text.is_empty() && !self.text.ends_with([' ', '\n', '\t']) {
                self.text.push(' ');
            }
        }
        look.styles
            .into_iter()
            .for_each(|style| self.add_span(start, style));
    }

    fn add_span(&mut self, start: usize, style: Style) {
        let range = start..self.text.len();
        // Far fewer than this end at the same byte.
        let mut last = self.spans.iter_mut().rev().take(10);
        match last.find(|span| span.range.end == start && span.style == style) {
            Some(span) => span.range.end = range.end,
            None => self.spans.push(Span { range, style }),
        }
    }

    /// Ends the block.
    pub fn flush(&mut self) {
        let mut text = take(&mut self.text);
        let mut spans = take(&mut self.spans);
        text.truncate(text.trim_end_matches([' ', '\n']).len());
        if text.bytes().all(|byte| byte.is_ascii_whitespace()) {
            return;
        }

        for span in &mut spans {
            span.range.end = span.range.end.min(text.len());
        }
        spans.retain(|span| span.range.start < span.range.end);
        self.push(self.look().kind, text, spans);

        for frame in &mut self.frames {
            if matches!(frame.look.kind, Kind::Entry(_)) {
                frame.look.kind = Kind::Paragraph;
            }
        }
    }

    fn push(&mut self, kind: Kind, text: String, spans: Vec<Span>) {
        if text.is_empty() {
            let counted = self.counted.len()..self.counted.len();
            self.runs.push(Run {
                block: self.blocks.len(),
                byte: 0,
                counted,
            });
        }
        let look = self.look();
        self.blocks.push(Block {
            kind,
            text,
            spans,
            align: look.align,
            right_to_left: look.right_to_left,
            depth: look.depth,
            page_break: take(&mut self.page_break),
            ids: take(&mut self.ids),
            ends: Vec::new(),
        });
    }
}
