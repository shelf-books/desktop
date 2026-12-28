// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

//! Opens books from memory. Nothing here touches the disk or the network.

mod archive;
mod css;
mod docx;
mod epub;
mod fiction_book;
mod html;
mod kindle;
mod markup;
mod mobi;
mod pages;
mod pdf;
mod section;

pub use image::RgbaImage;
pub use pages::{PagePosition, Pages, picture};
pub use section::{Align, Block, Kind, Section, Span, Style};

use anyhow::{Context, Result, bail, ensure};
use archive::Archive;
use chardetng::{EncodingDetector, Iso2022JpDetection, Utf8Detection};
use encoding_rs::{Encoding, UTF_8};
use section::Builder;
use serde::{Deserialize, Serialize};
use std::{borrow::Cow, error::Error, fmt, ops::Range};

const MAX_FILE: u64 = 64 * 1024 * 1024;
/// The start of books for newer Kindles that are encrypted.
const PROTECTED_KINDLE: &[u8] = b"\xeaDRMION\xee";
/// Enough of a text to see whether it is markup.
const HEAD: usize = 4096;
const LONGEST_WRAPPED_LINE: usize = 100;
const QUOTE_LENGTH: usize = 32;
const LONGEST_MARK: usize = 4;
/// In bytes. A link to something longer leads to a chapter.
const LONGEST_NOTE: usize = 10_000;

/// The book needs a key or password. Found with `error.is::<Protected>()`.
#[derive(Debug)]
pub struct Protected;

impl fmt::Display for Protected {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("The book is copy-protected or needs a password")
    }
}

impl Error for Protected {}

pub struct Book {
    pub title: String,
    pub author: String,
    pub language: String,
    pub isbn: String,
    pub series: String,
    /// 0 if it is not known.
    pub volume: i64,
    pub subjects: Vec<String>,
    /// Not decoded. A PDF has none, there `Pages::cover` draws the first page.
    pub cover: Option<Vec<u8>>,
    /// Whether pages are turned from right to left.
    pub right_to_left: bool,
    pub content: Content,
}

pub enum Content {
    Text(Text),
    Pages(Pages),
}

impl Book {
    fn new(content: Content) -> Self {
        Self {
            title: String::new(),
            author: String::new(),
            language: String::new(),
            isbn: String::new(),
            series: String::new(),
            volume: 0,
            subjects: Vec::new(),
            cover: None,
            right_to_left: false,
            content,
        }
    }
}

/// The whole part of a number like 2.0.
fn volume(text: &str) -> i64 {
    text.trim().parse::<f64>().unwrap_or(0.0) as i64
}

pub struct Text {
    /// Never empty.
    pub sections: Vec<SectionInfo>,
    pub contents: Vec<Chapter>,
    source: Source,
}

pub struct SectionInfo {
    /// Path in the archive, empty for books that are one file.
    pub path: String,
    /// The share of the whole book it covers, from 0 to 1.
    pub part: Range<f64>,
}

/// An entry of the table of contents. `depth` starts at 0.
#[derive(Debug, PartialEq)]
pub struct Chapter {
    pub title: String,
    pub depth: usize,
    /// For `Text::follow`.
    pub target: String,
}

type Pictures = Box<dyn Fn(&str) -> Result<Vec<u8>> + Send + Sync>;

enum Source {
    /// Each section is a file of its own.
    Archive(Archive),
    /// All sections are parts of the same file.
    Whole(Vec<Section>, Pictures),
}

/// A position that means the same on every device.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Position {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    pub offset: usize,
    pub quote: String,
    pub part: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Place {
    pub section: usize,
    pub block: usize,
    pub byte: usize,
}

/// Opens a book. `name` is its file name.
pub fn open(bytes: Vec<u8>, name: &str) -> Result<Book> {
    let (stem, extension) = name.rsplit_once('.').unwrap_or((name, ""));
    let mut book = if bytes.starts_with(b"PK") {
        open_archive(Archive::open(bytes)?)?
    } else if pdf::is_pdf(&bytes) {
        pdf::open(bytes)?
    } else if mobi::is_mobi(&bytes) {
        mobi::open(bytes)?
    } else {
        ensure!(!bytes.starts_with(PROTECTED_KINDLE), Protected);
        ensure!(bytes.len() as u64 <= MAX_FILE, "The file is too large");
        match extension.to_lowercase().as_str() {
            "txt" | "text" => open_text(&bytes),
            "fb2" => fiction_book::open(&decode_markup(&bytes))?,
            "html" | "htm" | "xhtml" => html::open(&bytes)?,
            _ => bail!("Shelf cannot read this kind of file"),
        }
    };

    if book.title.is_empty() {
        book.title = stem.into();
    }
    Ok(book)
}

/// The ending that fits the content of a file whose name is not known.
pub fn ending(bytes: Vec<u8>) -> Result<&'static str> {
    ensure!(!bytes.starts_with(PROTECTED_KINDLE), Protected);
    if bytes.starts_with(b"PK") {
        let archive = Archive::open(bytes)?;
        let ending = archive_ending(&archive);
        if ending == "cbz" {
            pages::open_comic(archive)?;
        }
        return Ok(ending);
    }
    if pdf::is_pdf(&bytes) {
        return Ok("pdf");
    }
    if mobi::is_mobi(&bytes) {
        return Ok("mobi");
    }

    let head = decode(&bytes[..bytes.len().min(HEAD)], guess_encoding).to_lowercase();
    let is_text = !head.contains('\0') && !head.starts_with("{\\rtf");
    ensure!(is_text, "Shelf cannot read this kind of file");
    Ok(if head.contains("<fictionbook") {
        "fb2"
    } else if head.contains("<html") || head.contains("<!doctype html") {
        "html"
    } else {
        "txt"
    })
}

fn archive_ending(archive: &Archive) -> &'static str {
    let has = |end: &str| archive.names().any(|name| name.ends_with(end));
    if has("META-INF/container.xml") || has(".opf") {
        "epub"
    } else if archive.size(docx::DOCUMENT).is_some() {
        "docx"
    } else if has(".fb2") {
        "fb2.zip"
    } else {
        "cbz"
    }
}

fn open_archive(archive: Archive) -> Result<Book> {
    match archive_ending(&archive) {
        "epub" => epub::open(archive),
        "docx" => docx::open(archive),
        "fb2.zip" => {
            let path = archive.names().find(|name| name.ends_with(".fb2"));
            fiction_book::open(&archive.text(&path.context("No book")?)?)
        }
        _ => pages::open_comic(archive),
    }
}

fn open_text(bytes: &[u8]) -> Book {
    let text = decode(bytes, guess_encoding);
    let is_wrapped = text
        .lines()
        .all(|it| it.chars().count() <= LONGEST_WRAPPED_LINE);

    let mut builder = Builder::whole();
    for line in text.lines() {
        let is_new =
            !is_wrapped || line.is_empty() || line.starts_with(char::is_whitespace);
        if is_new {
            builder.flush();
            builder.cut_if_long(true);
        }
        builder.text(line);
        builder.text("\n");
    }
    Book::new(Text::whole(builder.finish(0), Vec::new(), no_pictures()))
}

fn no_pictures() -> Pictures {
    Box::new(|_| bail!("The book has no pictures"))
}

/// Gives every heading an id, so that a table of contents can lead to it.
fn list_headings(sections: &mut [Section]) -> Vec<Chapter> {
    let mut chapters: Vec<Chapter> = Vec::new();
    for block in sections.iter_mut().flat_map(|section| &mut section.blocks) {
        let Kind::Heading(level) = block.kind else {
            continue;
        };
        let id = format!("shelf-heading-{}", chapters.len());
        chapters.push(Chapter {
            title: block.text.replace('\n', " "),
            depth: level.into(),
            target: format!("#{id}"),
        });
        block.ids.push(id);
    }

    let highest = chapters.iter().map(|it| it.depth).min().unwrap_or_default();
    chapters.iter_mut().for_each(|it| it.depth -= highest);
    chapters
}

/// Adds the share of the book to the path and size of each section.
fn with_parts(files: Vec<(String, u64)>) -> Vec<SectionInfo> {
    let total = files.iter().map(|(_, size)| size).sum::<u64>().max(1) as f64;
    let mut end = 0;
    let section = |(path, size)| {
        let start = end;
        end += size;
        SectionInfo {
            path,
            part: start as f64 / total..end as f64 / total,
        }
    };
    files.into_iter().map(section).collect()
}

/// Reads text with `fallback` if it has no mark at the start and is not UTF-8.
fn decode(bytes: &[u8], fallback: fn(&[u8]) -> &'static Encoding) -> String {
    let marked = Encoding::for_bom(bytes).map(|(encoding, _)| encoding);
    let text = match std::str::from_utf8(bytes) {
        Ok(text) if marked.is_none() => text.into(),
        _ => marked.unwrap_or_else(|| fallback(bytes)).decode(bytes).0,
    };
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// Reads XML and HTML.
fn decode_markup(bytes: &[u8]) -> String {
    decode(bytes, |bytes| declared_encoding(bytes).unwrap_or(UTF_8))
}

fn declared_encoding(bytes: &[u8]) -> Option<&'static Encoding> {
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(1024)]);
    let (_, after) = head
        .split_once("encoding=")
        .or(head.split_once("charset="))?;
    let label = after.trim_start_matches(['"', '\'']);
    Encoding::for_label(
        label
            .split(['"', '\'', ' ', ';', '>', '?'])
            .next()?
            .as_bytes(),
    )
}

fn guess_encoding(bytes: &[u8]) -> &'static Encoding {
    let mut detector = EncodingDetector::new(Iso2022JpDetection::Deny);
    detector.feed(bytes, true);
    detector.guess(None, Utf8Detection::Allow)
}

impl Text {
    /// A book that is one file. Without `contents` its headings are used.
    fn whole(
        mut sections: Vec<Section>,
        contents: Vec<Chapter>,
        pictures: Pictures,
    ) -> Content {
        let files = sections.iter().map(|it| {
            let size = it.blocks.iter().map(|block| block.text.len() as u64).sum();
            (String::new(), size)
        });
        Content::Text(Self {
            sections: with_parts(files.collect()),
            contents: match contents.is_empty() {
                true => list_headings(&mut sections),
                false => contents,
            },
            source: Source::Whole(sections, pictures),
        })
    }

    pub fn section(&self, number: usize) -> Result<Section> {
        Ok(self.read(number)?.into_owned())
    }

    fn read(&self, number: usize) -> Result<Cow<'_, Section>> {
        match &self.source {
            Source::Archive(archive) => {
                let info = self.sections.get(number).context("No such section")?;
                Ok(Cow::Owned(archive.section(&info.path, number)?))
            }
            Source::Whole(sections, _) => {
                let section = sections.get(number).context("No such section")?;
                Ok(Cow::Borrowed(section))
            }
        }
    }

    /// The bytes of a picture, not decoded.
    pub fn image(&self, path: &str) -> Result<Vec<u8>> {
        match &self.source {
            Source::Archive(archive) => archive.bytes(path),
            Source::Whole(_, pictures) => pictures(path),
        }
    }

    /// Where a link or an entry of the table of contents leads to.
    pub fn follow(&self, target: &str) -> Option<Place> {
        let (path, id) = target.split_once('#').unwrap_or((target, ""));
        let numbers = 0..self.sections.len();
        let mut numbers = numbers.filter(|number| self.sections[*number].path == path);
        let place = |section, block| Place {
            section,
            block,
            byte: 0,
        };
        let first = place(numbers.clone().next()?, 0);
        if id.is_empty() {
            return Some(first);
        }

        let found = numbers.find_map(|number| {
            let section = self.read(number).ok()?;
            let mut blocks = section.blocks.iter();
            let block = blocks.position(|block| block.ids.iter().any(|it| it == id))?;
            Some(place(number, block))
        });
        found.or(Some(first))
    }

    /// The note that belongs to the link at a byte of a block, if it is the mark of one.
    pub fn note(&self, block: &Block, byte: usize) -> Option<Vec<Block>> {
        let mut spans = block.spans.iter().filter(|it| it.range.contains(&byte));
        let (link, target) = spans.find_map(|span| match &span.style {
            Style::Link(target) => Some((&span.range, target)),
            _ => None,
        })?;
        let shown = &block.text[link.clone()];
        let mark = mark_in(shown)?;
        // A mark before all text is the way back from a note.
        let is_first = block.text[..link.start].trim().is_empty();
        let is_chapter = self.contents.iter().any(|it| *it.target == **target);
        if is_first || is_chapter {
            return None;
        }

        let (_, id) = target.split_once('#')?;
        let place = self.follow(target)?;
        let section = self.read(place.section).ok()?;
        let blocks = &section.blocks[place.block..];
        if !blocks.first()?.ids.iter().any(|it| it == id) {
            return None;
        }
        let last = blocks
            .iter()
            .position(|it| it.ends.iter().any(|it| it == id));
        // The number of a note can be a paragraph of its own.
        let text = blocks.iter().position(|it| mark_in(&it.text).is_none())?;
        let note = &blocks[..=last.unwrap_or(0).max(text)];

        let is_raised = block
            .spans
            .iter()
            .any(|it| it.style == Style::Raised && it.range.contains(&byte));
        let is_number = mark.chars().all(char::is_alphanumeric);
        let is_same = note[0]
            .text
            .trim_start_matches(['[', '('])
            .starts_with(mark)
            || matches!(note[0].kind, Kind::Entry(Some(it)) if it.to_string() == mark);
        let is_mark = is_raised || !is_number || shown.trim() != mark || is_same;
        let length = note.iter().map(|it| it.text.len()).sum::<usize>();
        (is_mark && length <= LONGEST_NOTE).then(|| note.to_vec())
    }

    pub fn position(&self, section: &Section, block: usize, byte: usize) -> Position {
        let start = section.counted_before(block, byte);
        let (before, after) = section.counted.split_at(start);
        let path = &self.sections[section.number].path;
        Position {
            file: Some(path.clone()).filter(|path| !path.is_empty()),
            offset: before.chars().count(),
            quote: after.chars().take(QUOTE_LENGTH).collect(),
            part: self.part_at(section, start),
        }
    }

    /// The best place there is, also if the text has changed.
    pub fn find(&self, position: &Position) -> Place {
        self.find_in_file(position)
            .or_else(|| self.find_in_book(position))
            .unwrap_or_else(|| self.find_part(position.part))
    }

    fn find_in_file(&self, position: &Position) -> Option<Place> {
        let path = position.file.as_deref().unwrap_or_default();
        let number = self
            .sections
            .iter()
            .position(|section| section.path == path)?;
        let section = self.section(number).ok()?;
        let target = byte_of(&section.counted, position.offset);
        let found = nearest(&section.counted, &position.quote, target)?;
        Some(self.place(&section, found))
    }

    fn find_in_book(&self, position: &Position) -> Option<Place> {
        let files = match &self.source {
            Source::Archive(_) => self.sections.len(),
            Source::Whole(..) => 1,
        };
        let found = (0..files).filter_map(|number| {
            let section = self.section(number).ok()?;
            let target = self.byte_at(&section, position.part);
            let found = nearest(&section.counted, &position.quote, target)?;
            let distance = (self.part_at(&section, found) - position.part).abs();
            Some((distance, self.place(&section, found)))
        });
        found
            .min_by(|(one, _), (other, _)| one.total_cmp(other))
            .map(|(_, place)| place)
    }

    fn find_part(&self, part: f64) -> Place {
        let number = self
            .sections
            .partition_point(|section| section.part.end <= part);
        let number = number.min(self.sections.len() - 1);
        match self.section(number) {
            Ok(section) => self.place(&section, self.byte_at(&section, part)),
            Err(_) => Place {
                section: number,
                ..Place::default()
            },
        }
    }

    fn file_part(&self, section: &Section) -> Range<f64> {
        match &self.source {
            Source::Archive(_) => self.sections[section.number].part.clone(),
            Source::Whole(..) => 0.0..1.0,
        }
    }

    fn part_at(&self, section: &Section, byte: usize) -> f64 {
        let part = self.file_part(section);
        let before = section.counted[..byte].chars().count() as f64;
        let all = section.counted.chars().count().max(1) as f64;
        part.start + before / all * (part.end - part.start)
    }

    fn byte_at(&self, section: &Section, part: f64) -> usize {
        let file = self.file_part(section);
        let share = ((part - file.start) / (file.end - file.start)).clamp(0.0, 1.0);
        let offset = share * section.counted.chars().count() as f64;
        byte_of(&section.counted, offset as usize)
    }

    fn place(&self, section: &Section, byte: usize) -> Place {
        let sections = match &self.source {
            Source::Archive(_) => std::slice::from_ref(section),
            Source::Whole(sections, _) => sections,
        };
        let place = sections.iter().find_map(|section| section.place_of(byte));
        place.unwrap_or_else(|| sections[sections.len() - 1].end())
    }
}

/// The number or sign of a note, such as `12` in `[12]`.
fn mark_in(text: &str) -> Option<&str> {
    let mark = text.trim().trim_matches(['[', ']', '(', ')', '.']);
    let is_known = |it: char| it.is_alphanumeric() || "*†‡§¶".contains(it);
    let is_mark = !mark.is_empty()
        && mark.chars().count() <= LONGEST_MARK
        && mark.chars().all(is_known);
    is_mark.then_some(mark)
}

fn byte_of(text: &str, offset: usize) -> usize {
    text.char_indices()
        .nth(offset)
        .map_or(text.len(), |(byte, _)| byte)
}

/// The start of the quote closest to `target`, the earlier one if two are equally close.
fn nearest(text: &str, quote: &str, target: usize) -> Option<usize> {
    let end = text.floor_char_boundary(target.saturating_add(quote.len()));
    let before = text[..end].rfind(quote);
    let after = text[target..].find(quote).map(|start| target + start);
    let distance =
        |found: &usize| text[target.min(*found)..target.max(*found)].chars().count();
    before.into_iter().chain(after).min_by_key(distance)
}
