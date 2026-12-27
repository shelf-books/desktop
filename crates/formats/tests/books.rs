// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use formats::{Align, Book, Chapter, Kind, Place, Position, Section, Style, open};
use std::io::{Cursor, Write};
use zip::{ZipWriter, write::SimpleFileOptions};

const CONTAINER: &str = r#"<container><rootfiles>
    <rootfile full-path="OEBPS/book.opf"/></rootfiles></container>"#;

fn archive(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in files {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn package(manifest: &str, count: usize) -> String {
    let items: String = (0..count)
        .map(|n| format!(r#"<item id="c{n}" href="text/{n}.xhtml"/>"#))
        .collect();
    let spine: String = (0..count)
        .map(|n| format!(r#"<itemref idref="c{n}"/>"#))
        .collect();
    format!(
        r#"<package xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata>
        <dc:title>Salt &amp; Paper</dc:title><dc:creator>Ada Lindholm</dc:creator>
        <dc:language>de</dc:language><dc:identifier>urn:uuid:1</dc:identifier>
        <dc:identifier>urn:isbn:978-3-16-148410-0</dc:identifier>
        </metadata><manifest>{manifest}{items}</manifest>
        <spine>{spine}</spine></package>"#
    )
}

fn epub(chapters: &[&str], manifest: &str, more: &[(&str, &[u8])]) -> Book {
    let package = package(manifest, chapters.len());
    let names: Vec<_> = (0..chapters.len())
        .map(|n| format!("OEBPS/text/{n}.xhtml"))
        .collect();
    let mut files: Vec<(&str, &[u8])> = vec![
        ("META-INF/container.xml", CONTAINER.as_bytes()),
        ("OEBPS/book.opf", package.as_bytes()),
    ];
    files.extend(
        names
            .iter()
            .zip(chapters)
            .map(|(name, text)| (&**name, text.as_bytes())),
    );
    files.extend(more);
    open(archive(&files), "book.epub").unwrap()
}

fn chapter(body: &str) -> (Book, Section) {
    let book = epub(&[&format!("<html><body>{body}</body></html>")], "", &[]);
    let section = book.text.section(0).unwrap();
    (book, section)
}

fn texts(section: &Section) -> Vec<&str> {
    section
        .blocks
        .iter()
        .map(|block| block.text.as_str())
        .collect()
}

#[test]
fn reads_metadata_cover_and_nested_contents() {
    let nav = r##"<html><body><nav epub:type="page-list"><a href="x">1</a></nav>
        <nav epub:type="toc"><h1>Contents</h1><ol>
        <li><a href="text/0.xhtml">One</a><ol><li><a href="text/0.xhtml#b">Part
        <i>b</i> of it</a></li></ol></li></ol></nav></body></html>"##;
    let book = epub(
        &["<html><head><title/></head><body><p>First</p>
            <p>Second <a id='b'/></p></body></html>"],
        r#"<item id="nav" href="nav.xhtml" properties="nav"/>
        <item href="a%20cover.png" properties="cover-image"/>"#,
        &[
            ("OEBPS/nav.xhtml", nav.as_bytes()),
            ("OEBPS/a cover.png", b"png"),
        ],
    );

    assert_eq!(
        (&*book.title, &*book.author, &*book.language, &*book.isbn),
        ("Salt & Paper", "Ada Lindholm", "de", "9783161484100")
    );
    assert_eq!(book.cover.as_deref(), Some(&b"png"[..]));
    let entry = |title: &str, depth, target: &str| Chapter {
        title: title.into(),
        depth,
        target: target.into(),
    };
    let contents = [
        entry("One", 0, "OEBPS/text/0.xhtml"),
        entry("Part b of it", 1, "OEBPS/text/0.xhtml#b"),
    ];
    assert_eq!(book.text.contents, contents);
    let place = Place {
        section: 0,
        block: 1,
        byte: 0,
    };
    assert_eq!(book.text.follow(&contents[1].target), Some(place));
    assert_eq!(book.text.follow("missing.xhtml"), None);
}

#[test]
fn reads_epub_2_contents_and_the_cover_named_in_metadata() {
    let ncx = r#"<ncx><docTitle><text>Book</text></docTitle><navMap><navPoint>
        <navLabel><text>One</text></navLabel><content src="text/0.xhtml"/><navPoint>
        <navLabel><text>Inner</text></navLabel><content src="text/0.xhtml#x"/>
        </navPoint></navPoint></navMap></ncx>"#;
    let book = epub(
        &["<p>Text</p>"],
        r#"<item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>
        <meta name="cover" content="image"/><item id="image" href="c.jpg"/>"#,
        &[("OEBPS/toc.ncx", ncx.as_bytes()), ("OEBPS/c.jpg", b"jpg")],
    );

    let contents = book.text.contents.iter();
    let contents: Vec<_> = contents.map(|it| (it.title.as_str(), it.depth)).collect();
    assert_eq!(contents, [("One", 0), ("Inner", 1)]);
    assert_eq!(book.cover.as_deref(), Some(&b"jpg"[..]));
}

#[test]
fn reads_blocks_of_every_kind() {
    let (_, section) = chapter(
        r#"<h2>Title</h2><p>One
        two<br/>three <img src="../a%20b.png" alt="A map"/> four</p><hr/>
        <blockquote><p>Said</p></blockquote>
        <ol start="3"><li><p>Entry</p><p>More</p><ul><li>Inner</li></ul></li><li>Next</ol>
        <table><tr><td><p>a</p><p>b</p></td><th>c</th></tr>
        <tr><td/><td>d</td></tr></table>
        <p>&#160;</p><p> </p><pre>x
  y</pre>"#,
    );

    let image = Kind::Image {
        path: "OEBPS/a b.png".into(),
        description: "A map".into(),
    };
    let expected = [
        (Kind::Heading(2), "Title", 0),
        (Kind::Paragraph, "One two\nthree", 0),
        (image, "", 0),
        (Kind::Paragraph, "four", 0),
        (Kind::Line, "", 0),
        (Kind::Quote, "Said", 0),
        (Kind::Entry(Some(3)), "Entry", 1),
        (Kind::Paragraph, "More", 1),
        (Kind::Entry(None), "Inner", 2),
        (Kind::Entry(Some(4)), "Next", 1),
        (Kind::Row, "a\nb\tc", 0),
        (Kind::Row, "\td", 0),
        (Kind::Paragraph, "\u{a0}", 0),
        (Kind::Paragraph, "x\n  y", 0),
    ];
    let blocks = section.blocks.iter();
    let blocks: Vec<_> = blocks
        .map(|it| (it.kind.clone(), &*it.text, it.depth))
        .collect();
    assert_eq!(blocks, expected);
}

#[test]
fn applies_the_css_that_changes_meaning() {
    let css = "/* { */ @import 'x.css'; .note .loud, h9 { font-weight: 700 }
        p.mid { text-align: center !important } p { text-align: left; color: red }
        @media print { p { display: none } } .gone { display: none }
        .new { page-break-before: always } .calm { font-style: normal }";
    let page = r#"<html dir="rtl"><head><link rel="stylesheet" href="../s.css"/>
        <style>i { font-weight: bold }</style></head><body>
        <p class="mid">a<span class="gone">hidden</span></p>
        <p class="new note"><b class="loud">b</b> <em class="calm">c</em><i>d</i></p>
        <p dir="ltr" style="text-align:right">x<sup>2</sup><a href="1.xhtml#n">y</a></p>
        </body></html>"#;
    let book = epub(&[page], "", &[("OEBPS/s.css", css.as_bytes())]);
    let blocks = book.text.section(0).unwrap().blocks;

    let looks: Vec<_> = blocks
        .iter()
        .map(|it| (&*it.text, it.align, it.right_to_left, it.page_break))
        .collect();
    assert_eq!(
        looks,
        [
            ("a", Align::Center, Some(true), false),
            ("b cd", Align::Left, Some(true), true),
            ("x2y", Align::Right, Some(false), false),
        ]
    );
    let spans = |block: usize| -> Vec<_> {
        let spans = blocks[block].spans.iter();
        spans
            .map(|span| (span.range.clone(), span.style.clone()))
            .collect()
    };
    assert_eq!(
        spans(1),
        [
            (0..1, Style::Bold),
            (3..4, Style::Italic),
            (3..4, Style::Bold)
        ]
    );
    let link = Style::Link("OEBPS/text/1.xhtml#n".into());
    assert_eq!(spans(2), [(1..2, Style::Raised), (2..3, link)]);
}

#[test]
fn forgives_mistakes_in_markup() {
    let (_, section) = chapter(
        "<p>Fish & chips &nbsp;&unknown; &#151; &#0;<p>a</b> <i>b</p>c<br><br/>e
        <script>if (a < b) { '<p>' }</script><script/><P CLASS=x>d</P>",
    );
    let first = "Fish & chips \u{a0}&unknown; — \u{fffd}";
    assert_eq!(texts(&section), [first, "a b", "c", "e", "d"]);
}

#[test]
fn respects_the_declared_encoding() {
    let page = b"<?xml version='1.0' encoding='windows-1251'?><body>\xcc\xe8\xf0</body>";
    let package = package("", 1);
    let files: [(&str, &[u8]); 3] = [
        ("META-INF/container.xml", CONTAINER.as_bytes()),
        ("OEBPS/book.opf", package.as_bytes()),
        ("OEBPS/text/0.xhtml", page),
    ];
    let book = open(archive(&files), "book.epub").unwrap();
    assert_eq!(texts(&book.text.section(0).unwrap()), ["Мир"]);
}

#[test]
fn rejects_broken_and_hostile_books() {
    let valid = archive(&[("META-INF/container.xml", CONTAINER.as_bytes())]);
    assert!(open(valid[..valid.len() / 2].to_vec(), "half.epub").is_err());
    assert!(open(valid, "no-package.epub").is_err());
    assert!(open(b"PK\x03\x04 nonsense".to_vec(), "a.epub").is_err());
    assert!(open(b"%PDF-1.7".to_vec(), "a.pdf").is_err());

    let deep = "<div>".repeat(1_000_000);
    let bomb = "<body>".to_string() + &" ".repeat(65 * 1024 * 1024);
    let book = epub(&["<p>Good</p>", &deep, &bomb], "", &[("secret", b"")]);
    assert!(book.text.section(0).is_ok());
    assert!(book.text.section(1).is_err());
    assert!(book.text.section(2).is_err());
    assert!(book.text.section(3).is_err());
    assert!(book.text.image("../../etc/passwd").is_err());
}

#[test]
fn rejects_books_too_large_in_total() {
    let names: Vec<_> = (0..9).map(|n| format!("{n}.png")).collect();
    let files: Vec<_> = names
        .iter()
        .map(|name| (name.as_str(), &b"png"[..]))
        .collect();
    let mut bytes = archive(&files);
    let headers =
        (0..bytes.len() - 4).filter(|start| bytes[*start..].starts_with(b"PK\x01\x02"));
    for header in headers.collect::<Vec<_>>() {
        let claimed_size = 60 * 1024 * 1024u32;
        bytes[header + 24..header + 28].copy_from_slice(&claimed_size.to_le_bytes());
    }
    let error = open(bytes, "bomb.epub").err().unwrap();
    assert_eq!(error.to_string(), "The book is too large");
}

#[test]
fn skips_missing_files_and_keeps_links_in_the_archive() {
    let package = package(r#"<item id="c9" href="../../../0.xhtml"/>"#, 2);
    let package = package.replace("</spine>", r#"<itemref idref="c9"/></spine>"#);
    let files: [(&str, &[u8]); 4] = [
        ("META-INF/container.xml", CONTAINER.as_bytes()),
        ("OEBPS/book.opf", package.as_bytes()),
        ("OEBPS/text/1.xhtml", b"<p>Here</p>"),
        ("0.xhtml", b"<p>Root</p>"),
    ];
    let book = open(archive(&files), "book.epub").unwrap();
    let paths: Vec<_> = book
        .text
        .sections
        .iter()
        .map(|it| it.path.as_str())
        .collect();
    assert_eq!(paths, ["OEBPS/text/1.xhtml", "0.xhtml"]);
}

#[test]
fn positions_count_as_agreed() {
    let (book, section) = chapter(
        "<title>t</title><h1>Mo&shy;mo</h1> <img src='a.png' alt='no'/>
        <p>li\u{200b}sten<span hidden=''>XY</span>ed 😀</p>
        <!-- no --><style>no</style><script>no</script>
        <p>السلام عليكم</p><p><ruby>漢<rp>(</rp><rt>かん</rt><rp>)</rp></ruby>字</p>",
    );
    let shown = [
        "Mo\u{ad}mo",
        "",
        "li\u{200b}stened 😀",
        "السلام عليكم",
        "漢かん字",
    ];
    assert_eq!(texts(&section), shown);

    let places = [
        ((0, 0), 1, "MomolistenXYed😀السلامعليكم漢(かん)字"),
        ((0, 4), 3, "molistenXYed😀السلامعليكم漢(かん)字"),
        ((1, 0), 5, "listenXYed😀السلامعليكم漢(かん)字"),
        ((2, 9), 13, "ed😀السلامعليكم漢(かん)字"),
        ((2, 12), 15, "😀السلامعليكم漢(かん)字"),
        ((3, 13), 22, "عليكم漢(かん)字"),
        ((4, 3), 29, "かん)字"),
        ((4, 9), 32, "字"),
        ((4, 12), 33, ""),
    ];
    for ((block, byte), offset, quote) in places {
        let position = book.text.position(&section, block, byte);
        assert_eq!((position.offset, &*position.quote), (offset, quote));
        let found = book.text.find(&position);
        let again = book.text.position(&section, found.block, found.byte);
        assert_eq!(again, position);
    }
}

#[test]
fn positions_are_written_as_agreed() {
    let (book, section) = chapter("<p>Momo listened</p>");
    let position = book.text.position(&section, 0, 5);
    let json = serde_json::to_string(&position).unwrap();
    let start =
        r#"{"file":"OEBPS/text/0.xhtml","offset":4,"quote":"listened","part":0.33"#;
    assert!(json.starts_with(start), "{json}");
    let page: Position =
        serde_json::from_str(r#"{"offset":1,"quote":"","part":0}"#).unwrap();
    assert_eq!(page.file, None);
}

#[test]
fn finds_moved_text() {
    let book = epub(
        &["<p>one two one</p>", "<p>nine one six</p>", "<p>ten</p>"],
        "",
        &[],
    );
    let place = |section, byte| Place {
        section,
        block: 0,
        byte,
    };
    let find = |file: &str, offset, quote: &str, part| {
        let file = Some(file.to_string()).filter(|it| !it.is_empty());
        book.text.find(&Position {
            file,
            offset,
            quote: quote.into(),
            part,
        })
    };

    let first = "OEBPS/text/0.xhtml";
    assert_eq!(find(first, 6, "one", 0.9), place(0, 8));
    assert_eq!(find(first, 2, "one", 0.9), place(0, 0));
    assert_eq!(find(first, 0, "six", 0.0), place(1, 9));
    assert_eq!(find("gone", 0, "one", 0.6), place(1, 5));
    assert_eq!(find("", usize::MAX, "gone", 1.0), place(2, 3));
    assert_eq!(find("", 0, "gone", f64::NAN).section, 0);
}

#[test]
fn reads_plain_text_as_one_file() {
    let long = "word ".repeat(12_000) + "end";
    let source = format!("\u{feff}Eins\r\n\r\n{long}\r\nmomo\r\nlistened");
    let book = open(source.into_bytes(), "Mein Buch.txt").unwrap();
    assert_eq!(book.title, "Mein Buch");
    assert_eq!(book.text.sections.len(), 2);

    let section = book.text.section(1).unwrap();
    assert_eq!(texts(&section), ["momo", "listened"]);
    let position = book.text.position(&section, 1, 3);
    assert_eq!((position.file.as_deref(), position.offset), (None, 48_014));
    assert_eq!(position.quote, "tened");
    assert_eq!(
        book.text.find(&position),
        Place {
            section: 1,
            block: 1,
            byte: 3
        }
    );

    let across = book
        .text
        .position(&book.text.section(0).unwrap(), 1, long.len() - 3);
    assert_eq!(across.quote, "endmomolistened");
}

#[test]
fn joins_wrapped_lines_and_guesses_the_encoding() {
    let wrapped = open(b"One\ntwo.\n\nThree\n  four".to_vec(), "a.txt").unwrap();
    let section = wrapped.text.section(0).unwrap();
    assert_eq!(texts(&section), ["One two.", "Three", "four"]);

    let russian = "Все счастливые семьи похожи друг на друга";
    let (bytes, _, _) = encoding_rs::WINDOWS_1251.encode(russian);
    let book = open(bytes.into_owned(), "a.txt").unwrap();
    assert_eq!(texts(&book.text.section(0).unwrap()), [russian]);
    assert!(
        open(Vec::new(), "empty.txt")
            .unwrap()
            .text
            .section(0)
            .is_ok()
    );
}
