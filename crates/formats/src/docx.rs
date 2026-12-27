// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use crate::archive::Archive;
use crate::markup::{Document, Element, Item, resolve};
use crate::section::Builder;
use crate::{Book, Text};
use anyhow::Result;
use std::collections::HashMap;

pub const DOCUMENT: &str = "word/document.xml";
const MAX_PROPERTIES: usize = 50;
const MAX_PARENTS: usize = 10;
const MAX_LEVEL: usize = 8;

/// Settings, deleted text and copies for old versions of Word.
const SKIPPED: [&str; 9] = [
    "del", "fallback", "movefrom", "ppr", "rpr", "sectpr", "tblpr", "tcpr", "trpr",
];

#[derive(Clone, Default)]
struct Style {
    parent: String,
    css: String,
    heading: Option<usize>,
    list: Option<(String, usize)>,
}

#[derive(Default)]
struct Reader {
    builder: Builder,
    styles: HashMap<String, Style>,
    /// The definition of each list.
    lists: HashMap<String, String>,
    /// The first number of each level of a definition. Levels with bullets have none.
    starts: HashMap<(String, usize), usize>,
    numbers: HashMap<(String, usize), usize>,
    links: HashMap<String, String>,
    notes: HashMap<String, usize>,
    /// The number of the note that is being read.
    note: String,
    description: String,
}

pub fn open(archive: Archive) -> Result<Book> {
    let load = |path: &str| archive.document(path).unwrap_or_default();
    let (styles, core) = (load("word/styles.xml"), load("docProps/core.xml"));
    let mut reader = Reader {
        builder: Builder::whole(),
        styles: read_styles(&styles),
        ..Reader::default()
    };
    reader.read_numbering(&load("word/numbering.xml"));

    reader.read(&archive.document(DOCUMENT)?, &load(&links_of("document")));
    for name in ["footnotes", "endnotes"] {
        reader.read(&load(&format!("word/{name}.xml")), &load(&links_of(name)));
    }

    let language = styles.all("lang").find_map(|it| it.get("val"));
    let sections = reader.builder.finish(0);
    let pictures = Box::new(move |path: &str| archive.bytes(path));
    Ok(Book {
        title: core.text_of("title"),
        author: core.text_of("creator"),
        language: language.unwrap_or_default().into(),
        ..Book::new(Text::whole(sections, Vec::new(), pictures))
    })
}

fn links_of(name: &str) -> String {
    format!("word/_rels/{name}.xml.rels")
}

fn value(element: &Element) -> &str {
    element.get("val").unwrap_or_default()
}

fn level(text: &str) -> usize {
    text.parse().unwrap_or(0).min(MAX_LEVEL)
}

/// The properties of a style, paragraph or run, without those of its content.
fn properties(items: &[Item]) -> impl Iterator<Item = &Element> {
    let depth = items.first().map_or(0, |item| item.depth);
    items
        .iter()
        .filter(move |item| item.depth == depth)
        .map(|item| &item.element)
        .take(MAX_PROPERTIES)
}

/// The properties at the start of the paragraph or run at `index`.
fn own_properties(document: &Document, index: usize) -> &[Item] {
    let first = document.items.get(index + 1);
    let has_own = first.is_some_and(|it| {
        it.depth > document.items[index].depth
            && ["ppr", "rpr"].contains(&it.element.name.as_str())
    });
    match has_own {
        true => document.inside(index + 1),
        false => &[],
    }
}

fn css(property: &Element) -> &'static str {
    let is_on = !["0", "false", "off", "none"].contains(&value(property));
    match (property.name.as_str(), value(property)) {
        ("b", _) if is_on => "font-weight: bold;",
        ("b", _) => "font-weight: normal;",
        ("i", _) if is_on => "font-style: italic;",
        ("i", _) => "font-style: normal;",
        ("vertalign", "superscript") => "vertical-align: super;",
        ("vertalign", "subscript") => "vertical-align: sub;",
        ("vanish", _) if is_on => "display: none;",
        ("jc", "center") => "text-align: center;",
        ("jc", "right" | "end") => "text-align: right;",
        ("bidi", _) if is_on => "direction: rtl;",
        ("pagebreakbefore", _) if is_on => "break-before: page;",
        _ => "",
    }
}

fn read_styles(document: &Document) -> HashMap<String, Style> {
    let items = document.items.iter().enumerate();
    let styles = items.filter(|(_, item)| item.element.name == "style");
    let read = |(index, item): (usize, &Item)| {
        let mut style = Style::default();
        for element in properties(document.inside(index)) {
            match element.name.as_str() {
                "basedon" => style.parent = value(element).into(),
                "name" => style.heading = heading(value(element)),
                _ => {}
            }
        }
        for (offset, inner) in document.inside(index).iter().enumerate() {
            if ["ppr", "rpr"].contains(&inner.element.name.as_str()) {
                style.add(document.inside(index + 1 + offset));
            }
        }
        (
            item.element.get("styleid").unwrap_or_default().into(),
            style,
        )
    };
    styles.map(read).collect()
}

fn heading(name: &str) -> Option<usize> {
    let name = name.to_lowercase();
    match name.strip_prefix("heading ") {
        Some(number) => number.parse().ok(),
        None => (name == "title").then_some(1),
    }
}

impl Style {
    fn add(&mut self, items: &[Item]) {
        self.css.extend(properties(items).map(css));

        let find = |name| items.iter().find(|item| item.element.name == name);
        let outline = find("outlinelvl").and_then(|it| value(&it.element).parse().ok());
        self.heading = outline
            .filter(|level: &usize| *level < 9)
            .map(|level| level + 1)
            .or(self.heading);
        if let Some(list) = find("numid") {
            let level = find("ilvl").map_or(0, |it| level(value(&it.element)));
            self.list = Some((value(&list.element).into(), level));
        }
    }
}

impl Reader {
    fn read_numbering(&mut self, document: &Document) {
        let (mut definition, mut list) = (String::new(), String::new());
        let (mut depth, mut start) = (0, 1);
        for element in document.items.iter().map(|item| &item.element) {
            let get = |name| element.get(name).unwrap_or_default().to_string();
            match element.name.as_str() {
                "abstractnum" => definition = get("abstractnumid"),
                "lvl" => (depth, start) = (level(&get("ilvl")), 1),
                "start" => start = value(element).parse().unwrap_or(1),
                "numfmt" if !["bullet", "none"].contains(&value(element)) => {
                    self.starts.insert((definition.clone(), depth), start);
                }
                "num" => (definition, list) = (String::new(), get("numid")),
                "abstractnumid" => drop(self.lists.insert(list.clone(), get("val"))),
                _ => {}
            }
        }
    }

    fn read(&mut self, document: &Document, links: &Document) {
        let links = links.all("relationship");
        self.links = links
            .filter_map(|it| Some((it.get("id")?.into(), it.get("target")?.into())))
            .collect();

        let mut open: Vec<(usize, usize)> = Vec::new();
        let mut skipped = usize::MAX;
        for (index, item) in document.items.iter().enumerate() {
            while let Some((_, count)) = open.pop_if(|(depth, _)| *depth >= item.depth) {
                (0..count).for_each(|_| self.builder.close());
            }
            if item.depth > skipped {
                continue;
            }
            let is_skipped = SKIPPED.contains(&item.element.name.as_str());
            skipped = if is_skipped { item.depth } else { usize::MAX };
            if is_skipped {
                continue;
            }

            let elements = self.elements(document, index);
            elements.iter().for_each(|it| self.builder.open(it, ""));
            open.push((item.depth, elements.len()));
            self.builder.text(&self.text(document, item));
        }
        let left: usize = open.iter().map(|(_, count)| count).sum();
        (0..left).for_each(|_| self.builder.close());
    }

    /// The elements of HTML that mean the same.
    fn elements(&mut self, document: &Document, index: usize) -> Vec<Element> {
        let element = &document.items[index].element;
        let get = |name| element.get(name).unwrap_or_default();
        let one = |name, attributes: &[_]| vec![Element::named(name, attributes)];

        match element.name.as_str() {
            "p" => self.paragraph(own_properties(document, index)),
            "r" => {
                let style = self.style(own_properties(document, index), "rstyle");
                one("span", &[("style", &style.css)])
            }
            "tbl" => one("table", &[]),
            "tr" => one("tr", &[]),
            "tc" => one("td", &[]),
            "br" if get("type") == "page" => {
                one("div", &[("style", "break-before: page")])
            }
            "br" | "cr" => one("br", &[]),
            "bookmarkstart" => one("a", &[("id", get("name"))]),
            "hyperlink" => {
                let anchor = format!("#{}", get("anchor"));
                let link = self.links.get(get("id")).unwrap_or(&anchor);
                one("a", &[("href", link)])
            }
            "docpr" => {
                self.description = get("descr").into();
                Vec::new()
            }
            "blip" | "imagedata" => {
                let id = element.get("embed").or(element.get("id"));
                let Some(link) = id.and_then(|id| self.links.get(id)) else {
                    return Vec::new();
                };
                let path = resolve(DOCUMENT, link);
                one("img", &[("src", &path), ("alt", &self.description)])
            }
            "footnotereference" | "endnotereference" => {
                let id = note_id(element);
                let number = self.notes.len() + 1;
                self.notes.insert(id.clone(), number);
                let link = Element::named("a", &[("href", &format!("#{id}"))]);
                vec![Element::named("sup", &[]), link]
            }
            "footnote" | "endnote" => {
                let id = note_id(element);
                self.note = self.notes.get(&id).map_or("".into(), |it| format!("{it} "));
                one("div", &[("id", &id)])
            }
            _ => Vec::new(),
        }
    }

    fn text(&self, document: &Document, item: &Item) -> String {
        match item.element.name.as_str() {
            "t" => document.raw(item).into(),
            "tab" => " ".into(),
            "nobreakhyphen" => "\u{2011}".into(),
            "softhyphen" => "\u{ad}".into(),
            "footnotereference" | "endnotereference" => {
                self.notes[&note_id(&item.element)].to_string()
            }
            "footnoteref" | "endnoteref" => self.note.clone(),
            _ => String::new(),
        }
    }

    /// The style named in the properties, changed by the properties themselves.
    fn style(&self, items: &[Item], name: &str) -> Style {
        let named = items.iter().find(|item| item.element.name == name);
        let mut id = named.map_or("", |item| value(&item.element));
        let mut style = Style::default();
        for _ in 0..MAX_PARENTS {
            let Some(parent) = self.styles.get(id) else {
                break;
            };
            style.css.insert_str(0, &parent.css);
            style.heading = style.heading.or(parent.heading);
            style.list = style.list.or(parent.list.clone());
            id = &parent.parent;
        }
        style.add(items);
        style
    }

    fn paragraph(&mut self, items: &[Item]) -> Vec<Element> {
        let Style {
            css, heading, list, ..
        } = self.style(items, "pstyle");
        let style = [("style", css.as_str())];
        if let Some(level) = heading {
            return vec![Element::named(&format!("h{}", level.clamp(1, 6)), &style)];
        }
        let Some((list, level)) = list.filter(|(list, _)| list != "0") else {
            return vec![Element::named("p", &style)];
        };

        let mut elements: Vec<_> =
            (0..level).map(|_| Element::named("ul", &[])).collect();
        elements.push(match self.next_number(list, level) {
            Some(number) => Element::named("ol", &[("start", &number.to_string())]),
            None => Element::named("ul", &[]),
        });
        elements.push(Element::named("li", &style));
        elements
    }

    fn next_number(&mut self, list: String, level: usize) -> Option<usize> {
        let definition = self.lists.get(&list)?.clone();
        let start = *self.starts.get(&(definition, level))?;
        for deeper in level + 1..=MAX_LEVEL {
            self.numbers.remove(&(list.clone(), deeper));
        }
        let next = self.numbers.entry((list, level)).or_insert(start);
        let number = *next;
        *next = number.saturating_add(1);
        Some(number)
    }
}

fn note_id(element: &Element) -> String {
    let kind = element.name.trim_end_matches("reference");
    format!("{kind}-{}", element.get("id").unwrap_or_default())
}
