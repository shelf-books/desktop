// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use anyhow::{Result, ensure};
use encoding_rs::WINDOWS_1252;
use percent_encoding::percent_decode_str;
use quick_xml::escape::{resolve_html5_entity, unescape_with};
use quick_xml::events::{BytesRef, BytesStart, Event};
use quick_xml::reader::Reader;
use std::ops::Range;

const MAX_DEPTH: usize = 100;
const MAX_ELEMENTS: usize = 1_000_000;
const MAX_ATTRIBUTES: usize = 100;

const VOID: [&str; 11] = [
    "area", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "wbr",
];
const CLOSED_BY_THE_NEXT: [&str; 6] = ["p", "li", "td", "tr", "dt", "dd"];

pub enum Node<'a> {
    Open(Element),
    Text(&'a str),
    Close,
}

/// Names are in lower case and without their namespace.
pub struct Element {
    pub name: String,
    attributes: Vec<(String, String)>,
}

impl Element {
    pub fn named(name: &str, attributes: &[(&str, &str)]) -> Self {
        let own = |(key, value): &(&str, &str)| (key.to_string(), value.to_string());
        Self {
            name: name.into(),
            attributes: attributes.iter().map(own).collect(),
        }
    }

    fn new(tag: &BytesStart) -> Self {
        let attributes = tag
            .html_attributes()
            .with_checks(false)
            .flatten()
            .take(MAX_ATTRIBUTES)
            .map(|attribute| {
                let value = unescape_with(&attribute.value, resolve_html5_entity)
                    .map_or_else(|_| attribute.value.to_string(), |value| value.into());
                (attribute.key.local_name().as_ref().to_lowercase(), value)
            })
            .collect();

        Self {
            name: tag.local_name().as_ref().to_lowercase(),
            attributes,
        }
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        let found = self.attributes.iter().find(|(key, _)| key == name);
        found.map(|(_, value)| value.as_str())
    }

    pub fn set(&mut self, name: &str, value: String) {
        self.attributes.insert(0, (name.into(), value));
    }

    pub fn has(&self, name: &str, word: &str) -> bool {
        self.get(name)
            .is_some_and(|value| value.split_whitespace().any(|it| it == word))
    }
}

/// Reads XML and HTML. Mistakes in books are common, so it never fails because of them.
pub fn read(source: &str, mut visit: impl FnMut(Node)) -> Result<()> {
    let mut rest = source;
    let mut reader = tolerant(rest);
    let mut open: Vec<String> = Vec::new();
    let mut count = 0;

    while let Ok(event) = reader.read_event() {
        let is_empty = matches!(event, Event::Empty(_));
        match event {
            Event::Eof => break,
            Event::Text(text) => visit(Node::Text(&text)),
            Event::CData(text) => visit(Node::Text(&text)),
            Event::GeneralRef(entity) => visit(Node::Text(&resolve_entity(&entity))),
            Event::End(tag) => {
                let name = tag.local_name().as_ref().to_lowercase();
                let start = open
                    .iter()
                    .rposition(|it| *it == name)
                    .unwrap_or(open.len());
                open.drain(start..).for_each(|_| visit(Node::Close));
            }
            Event::Start(tag) | Event::Empty(tag) => {
                let element = Element::new(&tag);
                let name = element.name.clone();
                if CLOSED_BY_THE_NEXT.contains(&&*name) && open.last() == Some(&name) {
                    open.pop();
                    visit(Node::Close);
                }

                count += 1;
                ensure!(open.len() < MAX_DEPTH, "Elements are nested too deeply");
                ensure!(count <= MAX_ELEMENTS, "Too many elements");
                // In EPUB 3 a value is between the tags, where HTML has none.
                let has_value = name == "meta"
                    && element.get("property").is_some()
                    && element.get("content").is_none();
                visit(Node::Open(element));

                if is_empty || VOID.contains(&&*name) && !has_value {
                    visit(Node::Close);
                    continue;
                }
                let has_prefix = tag.name().as_ref().contains(':');
                if !has_prefix && (name == "script" || name == "style") {
                    rest = &rest[reader.buffer_position() as usize..];
                    let end = rest.find(&format!("</{}", tag.name().as_ref()));
                    let (raw, after) = rest.split_at(end.unwrap_or(rest.len()));
                    visit(Node::Text(raw));
                    rest = after;
                    reader = tolerant(rest);
                }
                open.push(name);
            }
            _ => {}
        }
    }

    open.iter().for_each(|_| visit(Node::Close));
    Ok(())
}

pub struct Item {
    pub element: Element,
    pub depth: usize,
    text: Range<usize>,
}

/// A small XML file: all elements in their order, and the text of all.
#[derive(Default)]
pub struct Document {
    pub items: Vec<Item>,
    text: String,
}

impl Document {
    pub fn read(source: &str) -> Result<Self> {
        let mut document = Self::default();
        let mut open = Vec::new();
        read(source, |node| match node {
            Node::Open(element) => {
                let start = document.text.len();
                open.push(document.items.len());
                document.items.push(Item {
                    element,
                    depth: open.len(),
                    text: start..start,
                });
            }
            Node::Text(text) => document.text.push_str(text),
            Node::Close => {
                let item = open.pop().and_then(|index| document.items.get_mut(index));
                item.into_iter()
                    .for_each(|item| item.text.end = document.text.len());
            }
        })?;
        Ok(document)
    }

    pub fn all(&self, name: &str) -> impl Iterator<Item = &Element> {
        self.items
            .iter()
            .map(|item| &item.element)
            .filter(move |it| it.name == name)
    }

    pub fn text(&self, item: &Item) -> String {
        let words: Vec<_> = self.text[item.text.clone()].split_whitespace().collect();
        words.join(" ")
    }

    /// Everything as written, with all white space.
    pub fn raw(&self, item: &Item) -> &str {
        &self.text[item.text.clone()]
    }

    pub fn text_of(&self, name: &str) -> String {
        let item = self.items.iter().find(|item| item.element.name == name);
        item.map(|item| self.text(item)).unwrap_or_default()
    }

    /// The elements inside of the one at `index`.
    pub fn inside(&self, index: usize) -> &[Item] {
        let items = &self.items[index + 1..];
        let depth = self.items[index].depth;
        let end = items.iter().position(|item| item.depth <= depth);
        &items[..end.unwrap_or(items.len())]
    }
}

fn tolerant(source: &str) -> Reader<&[u8]> {
    let mut reader = Reader::from_str(source);
    let config = reader.config_mut();
    config.check_end_names = false;
    config.allow_unmatched_ends = true;
    config.allow_dangling_amp = true;
    reader
}

fn resolve_entity(entity: &BytesRef) -> String {
    if let Some(text) = resolve_html5_entity(entity) {
        return text.into();
    }
    match entity.resolve_char_ref() {
        // Browsers read these as Windows-1252, and old books rely on it.
        Ok(Some(character @ '\u{80}'..='\u{9f}')) => {
            WINDOWS_1252.decode(&[character as u8]).0.into()
        }
        Ok(Some(character)) => character.into(),
        Ok(None) => format!("&{};", &**entity),
        Err(_) => '\u{fffd}'.into(),
    }
}

/// The path in the archive that a link in the file `base` leads to.
pub fn resolve(base: &str, link: &str) -> String {
    let path = link.split(['#', '?']).next().unwrap_or_default();
    if path.is_empty() {
        return base.into();
    }

    let path = percent_decode_str(path).decode_utf8_lossy();
    let folder = base.rsplit_once('/').map_or("", |(folder, _)| folder);
    let folder = if path.starts_with('/') { "" } else { folder };
    let mut parts = Vec::new();
    for part in folder.split('/').chain(path.split('/')) {
        match part {
            "" | "." => {}
            ".." => drop(parts.pop()),
            _ => parts.push(part),
        }
    }
    parts.join("/")
}

/// An address on the internet, or `path#id` in the archive.
pub fn target(base: &str, link: &str) -> String {
    if ["http://", "https://", "mailto:"]
        .iter()
        .any(|scheme| link.starts_with(scheme))
    {
        return link.into();
    }

    let path = resolve(base, link);
    match link.split_once('#') {
        Some((_, id)) => format!("{path}#{}", percent_decode_str(id).decode_utf8_lossy()),
        None => path,
    }
}
