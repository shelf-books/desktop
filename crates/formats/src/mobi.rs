// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

//! MOBI, and AZW3, which is the same container with the files of an EPUB joined into one.

use crate::kindle::{Database, Header, number};
use crate::markup::Element;
use crate::{Book, Chapter, MAX_FILE, Text, section};
use anyhow::{Context, Result, ensure};
use std::ops::Range;

const JOINED_FILES: usize = 8;

const AUTHOR: usize = 100;
const ISBN: usize = 104;
const SECOND_BOOK: usize = 121;
const COVER: usize = 201;
const TITLE: usize = 503;
const LANGUAGE: usize = 524;
const DIRECTION: usize = 527;

pub fn is_mobi(bytes: &[u8]) -> bool {
    bytes.get(60..68) == Some(b"BOOKMOBI")
}

pub fn open(bytes: Vec<u8>) -> Result<Book> {
    let database = Database::new(bytes)?;
    let first = Header::read(&database, 0)?;
    let first_picture = first.first_picture;
    // Many files contain the book twice, for old and for new Kindles.
    let second = first.field(SECOND_BOOK).and_then(|it| number(it, 0));
    let header = match second.map(|start| Header::read(&database, start)) {
        Some(Ok(second)) if second.version >= JOINED_FILES => second,
        _ => first,
    };

    let text = database.text(&header)?;
    let flows = flows(&database, &header, text.len());
    let html = text.get(flows[0].clone()).context("The text is missing")?;
    let (html, fragments) = match header.version >= JOINED_FILES {
        true => join(&database, &header, html)?,
        false => (html.into(), Vec::new()),
    };

    let contents = contents(&database, &header, &fragments).unwrap_or_default();
    let mut targets = link_targets(&String::from_utf8_lossy(&html), &fragments);
    targets.extend(contents.iter().map(|(position, _)| position));
    let html = header.decode(&mark(&html, targets));

    let load = |path: &str| {
        let flow = flows.get(base_32(path.strip_prefix("kindle:flow:")?)?)?;
        Some(header.decode(text.get(flow.clone())?))
    };
    let sections =
        section::read_whole(&html, load, |_, element| prepare(element, &fragments))?;
    let contents = contents.into_iter().map(|(_, chapter)| chapter).collect();

    let cover = header.field(COVER).and_then(|it| number(it, 0));
    let picture = move |number: usize| {
        let record = database.record(first_picture.saturating_add(number))?;
        anyhow::Ok(record.to_vec())
    };
    let get = |field| header.field(field).map(|it| header.decode(it));
    Ok(Book {
        title: get(TITLE).unwrap_or_else(|| header.decode(header.name())),
        author: get(AUTHOR).unwrap_or_default(),
        language: get(LANGUAGE).unwrap_or_default(),
        isbn: get(ISBN).unwrap_or_default(),
        cover: cover.and_then(|number| picture(number).ok()),
        right_to_left: get(DIRECTION).is_some_and(|it| it == "rtl"),
        ..Book::new(Text::whole(
            sections,
            contents,
            Box::new(move |path| picture(picture_number(path)?)),
        ))
    })
}

/// Pictures count from 1 in the text.
fn picture_number(path: &str) -> Result<usize> {
    let number = match path.strip_prefix("kindle:embed:") {
        Some(number) => base_32(number),
        None => path.parse().ok(),
    };
    let number = number.and_then(|number| number.checked_sub(1));
    number.with_context(|| format!("No picture {path}"))
}

fn base_32(text: &str) -> Option<usize> {
    usize::from_str_radix(text, 32).ok()
}

/// The parts of the text: first the book, then its stylesheets.
fn flows(database: &Database, header: &Header, length: usize) -> Vec<Range<usize>> {
    let table = header.flows.and_then(|number| database.record(number).ok());
    let table = table.and_then(|it| it.strip_prefix(b"FDST")?.get(8..));
    let flows = table.unwrap_or_default().as_chunks::<8>().0;
    let mut flows: Vec<_> = flows
        .iter()
        .filter_map(|flow| Some(number(flow, 0)?..number(flow, 4)?))
        .collect();
    if flows.is_empty() {
        flows.push(0..length);
    }
    flows
}

/// Puts the fragments of each file into its frame. Also returns where they start.
fn join(
    database: &Database,
    header: &Header,
    text: &[u8],
) -> Result<(Vec<u8>, Vec<usize>)> {
    let (Some(files), Some(fragments)) = (header.files, header.fragments) else {
        return Ok((text.into(), Vec::new()));
    };
    let files = database.index(files)?;
    let fragments = database.index(fragments)?;
    let starts: Vec<usize> = fragments
        .iter()
        .map(|it| String::from_utf8_lossy(&it.name).parse())
        .collect::<Result<_, _>>()?;

    let mut html = Vec::with_capacity(text.len());
    let mut moved = 0;
    let mut remaining = fragments.iter().zip(&starts);
    for file in &files {
        let mut next = file.value(6, 0)?;
        let mut take = |length: usize| {
            let part = text.get(next..next.saturating_add(length));
            next = next.saturating_add(length);
            part.context("A part of the text is missing")
        };
        html.extend(take(file.value(6, 1)?)?);

        for (fragment, start) in remaining.by_ref().take(file.value(1, 0)?) {
            let part = take(fragment.value(6, 1)?)?;
            let behind = html.len().checked_sub(*start);
            moved += behind.context("A part of the text is misplaced")? + part.len();
            ensure!(moved as u64 <= 8 * MAX_FILE, "The book is too large");
            html.splice(start..start, part.iter().copied());
        }
        ensure!(html.len() as u64 <= MAX_FILE, "The book is too large");
    }
    Ok((html, starts))
}

/// The table of contents, with the position of each entry in the text.
fn contents(
    database: &Database,
    header: &Header,
    fragments: &[usize],
) -> Result<Vec<(usize, Chapter)>> {
    let index = header.contents.context("No table of contents")?;
    let titles = database.strings(index)?;
    let entries = database.index(index)?;
    let chapters = entries.iter().filter_map(|entry| {
        let position = match entry.value(6, 0) {
            Ok(fragment) => {
                let start = fragments.get(fragment)?;
                start.checked_add(entry.value(6, 1).ok()?)?
            }
            Err(_) => entry.value(1, 0).ok()?,
        };
        let chapter = Chapter {
            title: header.decode(titles.get(entry.value(3, 0).ok()?)?),
            depth: entry.value(4, 0).unwrap_or_default(),
            target: format!("#{position}"),
        };
        Some((position, chapter))
    });
    let mut chapters: Vec<_> = chapters.collect();
    // The index has all chapters first, then all parts of chapters.
    chapters.sort_by_key(|(position, chapter)| (*position, chapter.depth));
    Ok(chapters)
}

fn link_targets(html: &str, fragments: &[usize]) -> Vec<usize> {
    let old = html.split("filepos=").skip(1).filter_map(|link| {
        let link = link.trim_start_matches(['"', '\'']);
        let end = link.find(|it: char| !it.is_ascii_digit())?;
        link[..end].parse().ok()
    });
    let new = html.split("kindle:pos:fid:").skip(1);
    old.chain(new.filter_map(|link| fragment_position(link, fragments)))
        .collect()
}

/// Reads `0001:off:0000000000`, a fragment and a place in it.
fn fragment_position(link: &str, fragments: &[usize]) -> Option<usize> {
    let start = fragments.get(base_32(link.get(..4)?)?)?;
    let offset = link.get(4..)?.strip_prefix(":off:")?.get(..10)?;
    start.checked_add(base_32(offset)?)
}

/// Adds an element with the position as its id wherever a link leads to.
fn mark(html: &[u8], mut targets: Vec<usize>) -> Vec<u8> {
    targets.sort_unstable();
    targets.dedup();
    let mut targets = targets.into_iter().peekable();
    let mut marked = Vec::with_capacity(html.len());
    let mut is_in_tag = false;
    for (index, byte) in html.iter().enumerate() {
        while !is_in_tag && let Some(target) = targets.next_if(|it| *it <= index) {
            marked.extend(format!("<a id=\"{target}\"/>").bytes());
        }
        is_in_tag = *byte == b'<' || is_in_tag && *byte != b'>';
        marked.push(*byte);
    }
    marked
}

fn prepare(element: &mut Element, fragments: &[usize]) {
    if element.name == "pagebreak" {
        element.name = "div".into();
        element.set("style", "break-before: page".into());
    }
    if let Some(picture) = element.get("recindex") {
        element.set("src", picture.into());
    }

    let link = element.get("href").unwrap_or_default();
    let position = match link.strip_prefix("kindle:pos:fid:") {
        Some(link) => fragment_position(link, fragments),
        None => element.get("filepos").and_then(|it| it.parse().ok()),
    };
    if let Some(position) = position {
        element.set("href", format!("#{position}"));
    }
}
