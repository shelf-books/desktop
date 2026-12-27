// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

//! The container of books for the Kindle: numbered records, packed text and indexes.

use crate::{MAX_FILE, Protected};
use anyhow::{Context, Result, bail, ensure};
use encoding_rs::{Encoding, UTF_8, WINDOWS_1252};
use std::collections::HashMap;

const PLAIN: usize = 1;
const PALM_DOC: usize = 2;
const HUFFMAN: usize = 17480;
const MAX_ENTRIES: usize = 100_000;
const MAX_VALUES: usize = 64;
/// Entries can share one text, so long texts would fill the memory.
const MAX_STRING: usize = 4096;
const MAX_PHRASE_DEPTH: usize = 100;
/// Phrases can be empty, so the length of the text is no limit.
const MAX_STEPS: usize = 64 * 1024 * 1024;

pub struct Database {
    bytes: Vec<u8>,
    starts: Vec<usize>,
}

pub struct Header {
    pub version: usize,
    pub first_picture: usize,
    pub contents: Option<usize>,
    pub flows: Option<usize>,
    pub files: Option<usize>,
    pub fragments: Option<usize>,
    start: usize,
    record: Vec<u8>,
    fields: HashMap<usize, Vec<u8>>,
    encoding: &'static Encoding,
}

pub struct Entry {
    pub name: Vec<u8>,
    values: HashMap<u8, Vec<usize>>,
}

/// Texts by their offset, as entries of an index name them.
pub struct Strings<'a>(Vec<&'a [u8]>);

fn short(bytes: &[u8], offset: usize) -> Option<usize> {
    let bytes = bytes.get(offset..)?.first_chunk()?;
    Some(u16::from_be_bytes(*bytes).into())
}

pub fn number(bytes: &[u8], offset: usize) -> Option<usize> {
    let bytes = bytes.get(offset..)?.first_chunk()?;
    Some(u32::from_be_bytes(*bytes) as usize)
}

/// Reads a number of any length. The highest bit marks its last byte.
fn next_number(bytes: &mut &[u8]) -> Result<usize> {
    let mut number = 0;
    for _ in 0..5 {
        let (byte, rest) = bytes.split_first().context("An index ends too early")?;
        *bytes = rest;
        number = number << 7 | usize::from(byte & 0x7f);
        if byte & 0x80 != 0 {
            break;
        }
    }
    Ok(number)
}

impl Header {
    pub fn read(database: &Database, start: usize) -> Result<Self> {
        let record = database.record(start)?;
        ensure!(
            record.get(16..20) == Some(b"MOBI"),
            "This is not a MOBI book"
        );
        ensure!(short(record, 12) == Some(0), Protected);

        let end = 16 + number(record, 20).context("The header is too short")?;
        let get = |offset| number(record, offset).filter(|_| offset + 4 <= end);
        let record_at = |offset| {
            let number = get(offset).filter(|it| *it != u32::MAX as usize)?;
            Some(start + number)
        };
        let has_fields = get(128).is_some_and(|flags| flags & 0x40 != 0);
        Ok(Self {
            version: get(36).unwrap_or_default(),
            first_picture: get(108).unwrap_or(usize::MAX),
            flows: record_at(192),
            contents: record_at(244),
            fragments: record_at(248),
            files: record_at(252),
            start,
            record: record.into(),
            fields: match has_fields {
                true => read_fields(record.get(end..).unwrap_or_default()),
                false => HashMap::new(),
            },
            encoding: match get(28) {
                Some(65001) => UTF_8,
                _ => WINDOWS_1252,
            },
        })
    }

    pub fn field(&self, number: usize) -> Option<&[u8]> {
        self.fields.get(&number).map(Vec::as_slice)
    }

    pub fn name(&self) -> &[u8] {
        let range = number(&self.record, 84).zip(number(&self.record, 88));
        let name =
            range.and_then(|(start, length)| self.record.get(start..start + length));
        name.unwrap_or_default()
    }

    pub fn decode(&self, bytes: &[u8]) -> String {
        self.encoding.decode_without_bom_handling(bytes).0.into()
    }

    /// The end of a record of text without the numbers added for old readers.
    fn without_extras<'a>(&self, mut record: &'a [u8]) -> &'a [u8] {
        let has_flags = number(&self.record, 20) >= Some(0xe4);
        let flags = short(&self.record, 242).filter(|_| has_flags).unwrap_or(0);
        let without =
            |record: &'a [u8], size| &record[..record.len().saturating_sub(size)];

        for _ in 0..(flags >> 1).count_ones() {
            let last = &record[record.len().saturating_sub(4)..];
            let size = last.iter().fold(0, |size, byte| {
                let size = if byte & 0x80 != 0 { 0 } else { size };
                size << 7 | usize::from(byte & 0x7f)
            });
            record = without(record, size);
        }
        if flags & 1 != 0 {
            let size = record.last().map_or(0, |byte| usize::from(byte & 3) + 1);
            record = without(record, size);
        }
        record
    }
}

/// The first value of each field.
fn read_fields(bytes: &[u8]) -> HashMap<usize, Vec<u8>> {
    let mut fields = HashMap::new();
    let mut rest = bytes.get(12..).filter(|_| bytes.starts_with(b"EXTH"));
    let count = number(bytes, 8).unwrap_or_default();
    for _ in 0..count {
        let Some(bytes) = rest else { break };
        let (Some(name), Some(size)) = (number(bytes, 0), number(bytes, 4)) else {
            break;
        };
        let value = bytes.get(8..size).unwrap_or_default();
        fields.entry(name).or_insert_with(|| value.to_vec());
        rest = bytes.get(size.max(8)..);
    }
    fields
}

impl Database {
    pub fn new(bytes: Vec<u8>) -> Result<Self> {
        let count = short(&bytes, 76).context("The file is too short")?;
        let starts = (0..count).map(|index| number(&bytes, 78 + index * 8));
        let starts = starts.collect::<Option<_>>();
        Ok(Self {
            starts: starts.context("The file is too short")?,
            bytes,
        })
    }

    pub fn record(&self, index: usize) -> Result<&[u8]> {
        let start = self.starts.get(index).copied().unwrap_or(usize::MAX);
        let end = self.starts.get(index.saturating_add(1));
        let record = self.bytes.get(start..*end.unwrap_or(&self.bytes.len()));
        record.with_context(|| format!("No record {index}"))
    }

    pub fn text(&self, header: &Header) -> Result<Vec<u8>> {
        let field = |offset| short(&header.record, offset).unwrap_or_default();
        let compression = field(0);
        let huffman = match compression {
            HUFFMAN => Some(Huffman::read(self, header)?),
            _ => None,
        };

        let mut text = Vec::new();
        let mut steps = MAX_STEPS;
        for index in 1..=field(8) {
            let record = header.without_extras(self.record(header.start + index)?);
            match (&huffman, compression) {
                (Some(huffman), _) => huffman.unpack(record, &mut text, &mut steps, 0)?,
                (_, PLAIN) => text.extend(record),
                (_, PALM_DOC) => unpack(record, &mut text)?,
                _ => bail!("The book is packed in an unknown way"),
            }
            ensure!(text.len() as u64 <= MAX_FILE, "The book is too large");
        }
        Ok(text)
    }

    /// The entries of an index, with their values by the number of a tag.
    pub fn index(&self, first: usize) -> Result<Vec<Entry>> {
        let head = self.record(first)?;
        let get = |offset| number(head, offset).context("An index is too short");
        let tags = head.get(get(4)?..).and_then(|it| it.strip_prefix(b"TAGX"));
        let tags = tags.context("An index has no tags")?;
        let read = |offset| number(tags, offset).context("An index is too short");
        let (end, control_length) = (read(0)?, read(4)?);
        let tags = tags.get(8..end.saturating_sub(4)).unwrap_or_default();

        let mut entries = Vec::new();
        for index in 1..=get(24)? {
            let record = self.record(first.saturating_add(index))?;
            let read = |offset| number(record, offset).context("An index is too short");
            let (table, count) = (read(20)?, read(24)?);
            for index in 0..count {
                let start = short(record, table + 4 + index * 2);
                let entry = start.and_then(|start| record.get(start..));
                let entry = entry.context("An entry of an index is missing")?;
                entries.push(Entry::read(entry, tags, control_length)?);
                ensure!(entries.len() <= MAX_ENTRIES, "An index is too large");
            }
        }
        Ok(entries)
    }

    /// The texts of an index, which follow its entries.
    pub fn strings(&self, first: usize) -> Result<Strings<'_>> {
        let head = self.record(first)?;
        let get = |offset| number(head, offset).context("An index is too short");
        let start = first.saturating_add(get(24)?).saturating_add(1);
        let records =
            (0..get(52)?).map_while(|it| self.record(start.checked_add(it)?).ok());
        Ok(Strings(records.collect()))
    }
}

impl<'a> Strings<'a> {
    pub fn get(&self, offset: usize) -> Option<&'a [u8]> {
        let mut text = self.0.get(offset >> 16)?.get(offset & 0xffff..)?;
        let length = next_number(&mut text).ok()?;
        text.get(..length.min(MAX_STRING))
    }
}

impl Entry {
    fn read(entry: &[u8], tags: &[u8], control_length: usize) -> Result<Self> {
        let too_short = "An entry of an index is too short";
        let (length, rest) = entry.split_first().context(too_short)?;
        let (name, rest) = rest
            .split_at_checked(usize::from(*length))
            .context(too_short)?;
        let (controls, mut rest) =
            rest.split_at_checked(control_length).context(too_short)?;

        let mut controls = controls.iter();
        let mut found = Vec::new();
        for &[tag, width, mask, is_end] in tags.as_chunks().0 {
            if is_end == 1 {
                controls.next();
                continue;
            }
            let bits = controls.as_slice().first().context(too_short)? & mask;
            if bits == 0 {
                continue;
            }
            let has_size = bits == mask && mask.count_ones() > 1;
            let amount = match has_size {
                true => next_number(&mut rest)?,
                false => usize::from(bits >> mask.trailing_zeros()) * usize::from(width),
            };
            found.push((tag, has_size, amount));
        }

        let mut values = HashMap::new();
        for (tag, has_size, amount) in found {
            let mut numbers = Vec::new();
            let start = rest.len();
            let is_done = |rest: &[u8], count| match has_size {
                true => start - rest.len() >= amount,
                false => count >= amount,
            };
            while !is_done(rest, numbers.len()) {
                numbers.push(next_number(&mut rest)?);
                ensure!(numbers.len() <= MAX_VALUES, "An entry is too large");
            }
            values.insert(tag, numbers);
        }
        Ok(Self {
            name: name.into(),
            values,
        })
    }

    pub fn value(&self, tag: u8, index: usize) -> Result<usize> {
        let value = self.values.get(&tag).and_then(|values| values.get(index));
        value.copied().context("An entry of an index is incomplete")
    }
}

/// Unpacks PalmDOC, which repeats earlier text.
fn unpack(record: &[u8], text: &mut Vec<u8>) -> Result<()> {
    let mut bytes = record.iter().copied();
    while let Some(byte) = bytes.next() {
        match byte {
            1..=8 => text.extend(bytes.by_ref().take(byte.into())),
            0x80..=0xbf => {
                let pair = u16::from_be_bytes([byte, bytes.next().unwrap_or(0)]);
                let distance = usize::from(pair & 0x3fff) >> 3;
                let start = text.len().checked_sub(distance);
                let start = start.filter(|_| distance > 0).context("Bad text")?;
                for index in 0..usize::from(pair & 7) + 3 {
                    text.push(text[start + index]);
                }
            }
            0xc0.. => text.extend([b' ', byte ^ 0x80]),
            _ => text.push(byte),
        }
    }
    Ok(())
}

/// Codes of different length for phrases, which can contain more codes.
struct Huffman<'a> {
    /// Length, whether that is certain and the highest code, by the first byte.
    codes: Vec<(usize, bool, u64)>,
    /// The lowest and highest code by length.
    ranges: Vec<(u64, u64)>,
    phrases: Vec<(&'a [u8], bool)>,
}

impl<'a> Huffman<'a> {
    fn read(database: &'a Database, header: &Header) -> Result<Self> {
        let get =
            |offset| number(&header.record, offset).context("The header is too short");
        let first = header.start.saturating_add(get(112)?);
        let table = database.record(first)?;
        ensure!(table.starts_with(b"HUFF"), "The table of codes is missing");
        let read =
            |offset| number(table, offset).context("The table of codes is too short");
        let highest =
            |code: usize, length: usize| (((code as u64) + 1) << (32 - length)) - 1;

        let (codes, ranges) = (read(8)?, read(12)?);
        let code = |index: usize| {
            let code = read(codes + index * 4)?;
            let length = code & 0x1f;
            Ok((length, code & 0x80 != 0, highest(code >> 8, length)))
        };
        let range = |length| {
            let start = ranges + (length - 1) * 8;
            let lowest = (read(start)? as u64) << (32 - length);
            Ok((lowest, highest(read(start + 4)?, length)))
        };
        let mut huffman = Self {
            codes: (0..256).map(code).collect::<Result<_>>()?,
            ranges: (1..=32).map(range).collect::<Result<_>>()?,
            phrases: Vec::new(),
        };
        for index in 1..get(116)? {
            huffman.add_phrases(database.record(first.saturating_add(index))?)?;
        }
        Ok(huffman)
    }

    fn add_phrases(&mut self, record: &'a [u8]) -> Result<()> {
        ensure!(
            record.starts_with(b"CDIC"),
            "The table of phrases is missing"
        );
        let read =
            |offset| number(record, offset).context("The table of phrases is short");
        let left = read(8)?.saturating_sub(self.phrases.len());
        let count = 1usize.checked_shl(read(12)? as u32).unwrap_or(0).min(left);
        for index in 0..count {
            let phrase = short(record, 16 + index * 2).and_then(|start| {
                let length = short(record, 16 + start)?;
                let start = 18 + start;
                let phrase = record.get(start..start + (length & 0x7fff))?;
                Some((phrase, length & 0x8000 != 0))
            });
            self.phrases.push(phrase.context("A phrase is missing")?);
        }
        Ok(())
    }

    fn unpack(
        &self,
        bytes: &[u8],
        text: &mut Vec<u8>,
        steps: &mut usize,
        depth: usize,
    ) -> Result<()> {
        ensure!(depth < MAX_PHRASE_DEPTH, "Phrases are nested too deeply");
        let end = bytes.len() * 8;
        let mut bit = 0;
        while bit < end {
            *steps = steps.checked_sub(1).context("The book is too large")?;
            let mut window = [0; 8];
            let next = window.iter_mut().zip(&bytes[bit / 8..]);
            next.for_each(|(target, byte)| *target = *byte);
            let code = u64::from_be_bytes(window) << (bit % 8) >> 32;

            let (mut length, is_certain, mut highest) = self.codes[(code >> 24) as usize];
            if !is_certain {
                let shorter = |(lowest, _): &&(u64, u64)| code < *lowest;
                let from = self.ranges.get(length.wrapping_sub(1)..);
                length += from.context("Bad code")?.iter().take_while(shorter).count();
                highest = self.ranges.get(length - 1).context("Bad code")?.1;
            }
            ensure!(length > 0, "Bad code");
            bit += length;
            if bit > end {
                break;
            }

            let index = highest.checked_sub(code).context("Bad code")? >> (32 - length);
            let phrase = self.phrases.get(index as usize);
            let (phrase, is_plain) = phrase.context("A phrase is missing")?;
            match is_plain {
                true => text.extend(*phrase),
                false => self.unpack(phrase, text, steps, depth + 1)?,
            }
            ensure!(text.len() as u64 <= MAX_FILE, "The book is too large");
        }
        Ok(())
    }
}
