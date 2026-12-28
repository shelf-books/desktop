// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use formats::{
    Align, Book, Chapter, Content, Kind, PagePosition, Pages, Place, Position, Protected,
    Section, Style, Text, ending, open, picture,
};
use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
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
        <dc:subject>Sea</dc:subject><dc:subject>Paper</dc:subject>
        <meta property="belongs-to-collection" id="c">Shores</meta>
        <meta property="group-position">2</meta>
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

fn text(book: &Book) -> &Text {
    match &book.content {
        Content::Text(text) => text,
        Content::Pages(_) => panic!("The book has pages"),
    }
}

fn pages(book: &Book) -> &Pages {
    match &book.content {
        Content::Pages(pages) => pages,
        Content::Text(_) => panic!("The book has text"),
    }
}

fn is_protected(bytes: Vec<u8>, name: &str) -> bool {
    let error = open(bytes, name).err().unwrap();
    error.is::<Protected>()
}

fn chapter(body: &str) -> (Book, Section) {
    let book = epub(&[&format!("<html><body>{body}</body></html>")], "", &[]);
    let section = text(&book).section(0).unwrap();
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
    assert_eq!((&*book.series, book.volume), ("Shores", 2));
    assert_eq!(book.subjects, ["Sea", "Paper"]);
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
    assert_eq!(text(&book).contents, contents);
    let place = Place {
        section: 0,
        block: 1,
        byte: 0,
    };
    assert_eq!(text(&book).follow(&contents[1].target), Some(place));
    assert_eq!(text(&book).follow("missing.xhtml"), None);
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

    let contents = text(&book).contents.iter();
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
    let blocks = text(&book).section(0).unwrap().blocks;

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
    assert_eq!(texts(&text(&book).section(0).unwrap()), ["Мир"]);
}

#[test]
fn rejects_broken_and_hostile_books() {
    let valid = archive(&[("META-INF/container.xml", CONTAINER.as_bytes())]);
    assert!(open(valid[..valid.len() / 2].to_vec(), "half.epub").is_err());
    assert!(open(valid, "no-package.epub").is_err());
    assert!(open(b"PK\x03\x04 nonsense".to_vec(), "a.epub").is_err());
    assert!(open(b"%PDF-1.7".to_vec(), "a.pdf").is_err());
    assert!(open(b"text".to_vec(), "a.doc").is_err());

    let deep = "<div>".repeat(1_000_000);
    let bomb = "<body>".to_string() + &" ".repeat(65 * 1024 * 1024);
    let book = epub(&["<p>Good</p>", &deep, &bomb], "", &[("secret", b"")]);
    assert!(text(&book).section(0).is_ok());
    assert!(text(&book).section(1).is_err());
    assert!(text(&book).section(2).is_err());
    assert!(text(&book).section(3).is_err());
    assert!(text(&book).image("../../etc/passwd").is_err());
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
    let paths: Vec<_> = text(&book)
        .sections
        .iter()
        .map(|it| it.path.as_str())
        .collect();
    assert_eq!(paths, ["OEBPS/text/1.xhtml", "0.xhtml"]);
}

#[test]
fn tells_notes_from_other_links() {
    let story = r##"<p>One<sup><a href="#a">1</a></sup> two<a href="#b">[2]</a>
        three<a href="1.xhtml#c">3</a> four<a href="#d">*</a> see <a href="#e">5</a>
        and <a href="#a">more</a><a href="#gone">[6]</a></p>
        <aside id="a"><p><a href="#x">1</a> First</p><p>and more</p></aside>
        <p id="b">Second</p><p>The story goes on.</p>
        <p><a id="d">*</a> Fourth</p><p>The story ends.</p><h2 id="e">V</h2>"##;
    let end = r##"<dl><dt id="c">3</dt><dd>Third</dd><dt id="f">4</dt></dl>"##;
    let book = epub(&[story, end], "", &[]);
    let text = text(&book);
    let section = text.section(0).unwrap();
    let block = &section.blocks[0];
    let links = block.spans.iter();
    let links = links.filter(|it| matches!(it.style, Style::Link(_)));
    let notes = links.map(|link| {
        let note = text.note(block, link.range.start).unwrap_or_default();
        note.into_iter().map(|it| it.text).collect::<Vec<_>>()
    });
    let expected: [&[&str]; 7] = [
        &["1 First", "and more"],
        &["Second"],
        &["3", "Third"],
        &["* Fourth"],
        &[],
        &[],
        &[],
    ];
    assert_eq!(notes.collect::<Vec<_>>(), expected);
    let back = &section.blocks[1];
    assert!(text.note(back, 0).is_none());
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
        let position = text(&book).position(&section, block, byte);
        assert_eq!((position.offset, &*position.quote), (offset, quote));
        let found = text(&book).find(&position);
        let again = text(&book).position(&section, found.block, found.byte);
        assert_eq!(again, position);
    }
}

#[test]
fn positions_are_written_as_agreed() {
    let (book, section) = chapter("<p>Momo listened</p>");
    let position = text(&book).position(&section, 0, 5);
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
        text(&book).find(&Position {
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
    assert_eq!(text(&book).sections.len(), 2);

    let section = text(&book).section(1).unwrap();
    assert_eq!(texts(&section), ["momo", "listened"]);
    let position = text(&book).position(&section, 1, 3);
    assert_eq!((position.file.as_deref(), position.offset), (None, 48_014));
    assert_eq!(position.quote, "tened");
    assert_eq!(
        text(&book).find(&position),
        Place {
            section: 1,
            block: 1,
            byte: 3
        }
    );

    let across =
        text(&book).position(&text(&book).section(0).unwrap(), 1, long.len() - 3);
    assert_eq!(across.quote, "endmomolistened");
}

#[test]
fn joins_wrapped_lines_and_guesses_the_encoding() {
    let wrapped = open(b"One\ntwo.\n\nThree\n  four".to_vec(), "a.txt").unwrap();
    let section = text(&wrapped).section(0).unwrap();
    assert_eq!(texts(&section), ["One two.", "Three", "four"]);

    let russian = "Все счастливые семьи похожи друг на друга";
    let (bytes, _, _) = encoding_rs::WINDOWS_1251.encode(russian);
    let book = open(bytes.into_owned(), "a.txt").unwrap();
    assert_eq!(texts(&text(&book).section(0).unwrap()), [russian]);
    assert!(
        text(&open(Vec::new(), "empty.txt").unwrap())
            .section(0)
            .is_ok()
    );
}

#[test]
fn tells_encrypted_epubs_from_those_that_hide_only_fonts() {
    let locked = |algorithm: &str| {
        let encryption = format!(
            r#"<encryption xmlns:enc="http://www.w3.org/2001/04/xmlenc#">
            <enc:EncryptedData><enc:EncryptionMethod Algorithm="{algorithm}"/>
            </enc:EncryptedData></encryption>"#
        );
        let package = package("", 1);
        archive(&[
            ("META-INF/container.xml", CONTAINER.as_bytes()),
            ("META-INF/encryption.xml", encryption.as_bytes()),
            ("OEBPS/book.opf", package.as_bytes()),
            ("OEBPS/text/0.xhtml", b"<p>Text</p>"),
        ])
    };
    assert!(open(locked("http://www.idpf.org/2008/embedding"), "a.epub").is_ok());
    assert!(open(locked("http://ns.adobe.com/pdf/enc#RC"), "a.epub").is_ok());
    let aes = "http://www.w3.org/2001/04/xmlenc#aes256-cbc";
    assert!(is_protected(locked(aes), "a.epub"));
}

#[test]
fn reads_html_with_its_headings_as_contents() {
    let page = "<html lang='de'><head><title>Salz</title>
        <meta name='author' content='Ada'></head><body><h2>Eins</h2><p>Text
        <a href='#n'>x</a></p><h3>Teil<br>a</h3><p id='n'>Ziel</p></body></html>";
    let book = open(page.into(), "a.HTML").unwrap();
    assert_eq!(
        (&*book.title, &*book.author, &*book.language),
        ("Salz", "Ada", "de")
    );

    let contents = text(&book).contents.iter();
    let contents: Vec<_> = contents.map(|it| (&*it.title, it.depth)).collect();
    assert_eq!(contents, [("Eins", 0), ("Teil a", 1)]);
    let block = |target: &str| text(&book).follow(target).unwrap().block;
    assert_eq!(block(&text(&book).contents[1].target), 2);
    assert_eq!(block("#n"), 3);
}

#[test]
fn splits_long_books_at_headings() {
    let chapter = format!("<a id='x'/><h1>One</h1><p>{}</p>", "word ".repeat(12_000));
    let last = chapter.replace("'x'", "'last'");
    let book = open((chapter.repeat(2) + &last).into(), "a.html").unwrap();
    assert_eq!(text(&book).sections.len(), 3);
    assert_eq!(text(&book).follow("#last").unwrap().section, 2);

    let place = text(&book).follow(&text(&book).contents[2].target);
    assert_eq!(place.unwrap().section, 2);
    let section = text(&book).section(2).unwrap();
    let position = text(&book).position(&section, 1, 5);
    assert_eq!((position.file, position.offset), (None, 96_013));
}

const FICTION_BOOK: &str = r##"<?xml version="1.0" encoding="windows-1251"?>
    <FictionBook xmlns:l="http://www.w3.org/1999/xlink"><description><title-info>
    <author><first-name>Ada</first-name><last-name>Lindholm</last-name></author>
    <book-title>Salt</book-title><coverpage><image l:href="#c.png"/></coverpage>
    <lang>ru</lang></title-info><document-info><author><first-name>No</first-name>
    </author></document-info><publish-info><isbn>9783161484100</isbn></publish-info>
    </description><body><title><p>Salt</p></title><section><title><p>One</p>
    <p>Storm</p></title><epigraph><p>Said</p></epigraph><p>A <emphasis>b</emphasis>
    <a l:href="#n1">1</a></p><image l:href="#c.png"/><poem><stanza><v>x</v><v>y</v>
    </stanza></poem></section></body><body name="notes"><section id="n1"><p>Note</p>
    </section></body><binary id="c.png" content-type="image/png">cG5
    n</binary></FictionBook>"##;

#[test]
fn reads_fb2_with_notes_and_pictures() {
    let zipped = archive(&[("salt.fb2", FICTION_BOOK.as_bytes())]);
    for (bytes, name) in [(FICTION_BOOK.into(), "a.fb2"), (zipped, "a.fb2.zip")] {
        let book = open(bytes, name).unwrap();
        assert_eq!(
            (&*book.title, &*book.author, &*book.language, &*book.isbn),
            ("Salt", "Ada Lindholm", "ru", "9783161484100")
        );
        assert_eq!(book.cover.as_deref(), Some(&b"png"[..]));

        let section = text(&book).section(0).unwrap();
        let shown = ["Salt", "One\nStorm", "Said", "A b 1", "", "x", "y", "Note"];
        assert_eq!(texts(&section), shown);
        assert_eq!(section.blocks[1].kind, Kind::Heading(2));
        assert_eq!(section.blocks[2].kind, Kind::Quote);
        let Kind::Image { path, .. } = &section.blocks[4].kind else {
            panic!("The picture is missing");
        };
        assert_eq!(text(&book).image(path).unwrap(), b"png");
        assert!(text(&book).image("other").is_err());

        let link = section.blocks[3].spans.last().unwrap();
        assert_eq!(link.style, Style::Link("#n1".into()));
        assert_eq!(text(&book).follow("#n1").unwrap().block, 7);
        assert_eq!(text(&book).contents.len(), 2);
        assert_eq!(text(&book).position(&section, 1, 0).offset, 4);
    }
}

fn word(body: &str) -> Book {
    let styles = r#"<w:styles><w:rPrDefault><w:lang w:val="de-DE"/></w:rPrDefault>
        <w:style w:styleId="Kopf"><w:name w:val="heading 2"/></w:style>
        <w:style w:styleId="Big"><w:basedOn w:val="Kopf"/><w:pPr><w:jc w:val="center"/>
        </w:pPr><w:rPr><w:b/></w:rPr></w:style>
        <w:style w:styleId="Loud"><w:rPr><w:i/></w:rPr></w:style></w:styles>"#;
    let numbering = r#"<w:numbering><w:abstractNum w:abstractNumId="7">
        <w:lvl w:ilvl="0"><w:start w:val="3"/><w:numFmt w:val="decimal"/></w:lvl>
        <w:lvl w:ilvl="1"><w:numFmt w:val="bullet"/></w:lvl></w:abstractNum>
        <w:num w:numId="1"><w:abstractNumId w:val="7"/></w:num></w:numbering>"#;
    let links = r#"<Relationships><Relationship Id="r1" Target="media/a.png"/>
        <Relationship Id="r2" Target="https://shlf.bid/"/></Relationships>"#;
    let notes = r#"<w:footnotes><w:footnote w:id="2"><w:p><w:r><w:footnoteRef/>
        <w:t>Below</w:t></w:r></w:p></w:footnote></w:footnotes>"#;
    let core = "<x><dc:title>Salt</dc:title><dc:creator>Ada</dc:creator></x>";
    let document = format!("<w:document><w:body>{body}</w:body></w:document>");
    let files: [(&str, &[u8]); 7] = [
        ("word/document.xml", document.as_bytes()),
        ("word/styles.xml", styles.as_bytes()),
        ("word/numbering.xml", numbering.as_bytes()),
        ("word/_rels/document.xml.rels", links.as_bytes()),
        ("word/footnotes.xml", notes.as_bytes()),
        ("docProps/core.xml", core.as_bytes()),
        ("word/media/a.png", b"png"),
    ];
    open(archive(&files), "a.docx").unwrap()
}

#[test]
fn reads_docx_with_styles_lists_notes_and_pictures() {
    let entry = |level: u8, text: &str| {
        format!(
            r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="1"/>
            </w:numPr></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#
        )
    };
    let body = r#"<w:p><w:pPr><w:pStyle w:val="Big"/><w:tabs><w:tab/></w:tabs></w:pPr>
        <w:r><w:t>Title</w:t></w:r></w:p>
        <w:p><w:pPr><w:rPr><w:b/></w:rPr></w:pPr><w:r><w:t xml:space="preserve">a </w:t>
        </w:r><w:r><w:rPr><w:rStyle w:val="Loud"/><w:b/></w:rPr><w:t>b</w:t></w:r>
        <w:del><w:r><w:t>gone</w:t></w:r></w:del>
        <w:r><w:footnoteReference w:id="2"/></w:r>
        <w:hyperlink r:id="r2"><w:r><w:t>c</w:t></w:r></w:hyperlink></w:p>"#;
    let end = r#"<w:tbl><w:tr><w:tc><w:p><w:r><w:t>x</w:t></w:r></w:p></w:tc>
        <w:tc><w:p><w:r><w:t>y</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
        <w:p><w:r><w:br w:type="page"/><w:drawing><wp:docPr descr="A map"/>
        <a:blip r:embed="r1"/></w:drawing></w:r></w:p>"#;
    let lists = [entry(0, "three"), entry(1, "dot"), entry(0, "four")].concat();
    let book = word(&format!("{body}{lists}{end}"));

    assert_eq!(
        (&*book.title, &*book.author, &*book.language),
        ("Salt", "Ada", "de-DE")
    );
    let section = text(&book).section(0).unwrap();
    let image = Kind::Image {
        path: "word/media/a.png".into(),
        description: "A map".into(),
    };
    let expected = [
        (Kind::Heading(2), "Title", 0),
        (Kind::Paragraph, "a b1c", 0),
        (Kind::Entry(Some(3)), "three", 1),
        (Kind::Entry(None), "dot", 2),
        (Kind::Entry(Some(4)), "four", 1),
        (Kind::Row, "x\ty", 0),
        (image, "", 0),
        (Kind::Paragraph, "1 Below", 0),
    ];
    let blocks = section.blocks.iter();
    let blocks: Vec<_> = blocks
        .map(|it| (it.kind.clone(), &*it.text, it.depth))
        .collect();
    assert_eq!(blocks, expected);

    assert_eq!(section.blocks[0].align, Align::Center);
    assert!(section.blocks[6].page_break);
    let spans = section.blocks[1].spans.iter();
    let spans: Vec<_> = spans.map(|it| (it.range.clone(), &it.style)).collect();
    let (note, link) = (
        Style::Link("#footnote-2".into()),
        Style::Link("https://shlf.bid/".into()),
    );
    let expected = [
        (2..3, &Style::Italic),
        (2..3, &Style::Bold),
        (3..4, &Style::Raised),
        (3..4, &note),
        (4..5, &link),
    ];
    assert_eq!(spans, expected);
    assert_eq!(text(&book).follow("#footnote-2").unwrap().block, 7);
    assert_eq!(text(&book).image("word/media/a.png").unwrap(), b"png");
}

/// Writes numbers at their offsets into a new record.
fn record(start: &[u8], length: usize, numbers: &[(usize, usize)]) -> Vec<u8> {
    let mut record = start.to_vec();
    record.resize(length, 0);
    for (offset, number) in numbers {
        let number = (*number as u32).to_be_bytes();
        record[*offset..offset + 4].copy_from_slice(&number);
    }
    record
}

fn database(records: &[Vec<u8>]) -> Vec<u8> {
    let mut bytes = record(b"Name", 78 + records.len() * 8, &[]);
    bytes[60..68].copy_from_slice(b"BOOKMOBI");
    bytes[76..78].copy_from_slice(&(records.len() as u16).to_be_bytes());
    for (index, record) in records.iter().enumerate() {
        let start = (bytes.len() as u32).to_be_bytes();
        bytes[78 + index * 8..][..4].copy_from_slice(&start);
        bytes.extend(record);
    }
    bytes
}

/// The first record. `packing` is that of the text, which has one record.
fn mobi_header(
    packing: usize,
    numbers: &[(usize, usize)],
    fields: &[(usize, &[u8])],
) -> Vec<u8> {
    let nothing = u32::MAX as usize;
    let mut header = record(b"", 256, &[(0, packing << 16), (8, 1 << 16)]);
    let start = [(20, 240), (28, 65001), (36, 6), (128, 0x40), (240, 0)];
    let unused = [192, 244, 248, 252].map(|offset| (offset, nothing));
    for (offset, number) in start.iter().chain(&unused).chain(numbers) {
        let number = (*number as u32).to_be_bytes();
        header[*offset..offset + 4].copy_from_slice(&number);
    }
    header[16..20].copy_from_slice(b"MOBI");
    header.extend(record(b"EXTH", 12, &[(8, fields.len())]));
    for (field, value) in fields {
        header.extend(record(b"", 8, &[(0, *field), (4, 8 + value.len())]));
        header.extend(*value);
    }
    header
}

/// An index with numbers below 128. Every tag has a control byte of its own.
fn index(tags: &[(u8, u8)], entries: &[(&str, &[u8])], strings: usize) -> [Vec<u8>; 2] {
    let end = 12 + tags.len() * 8 + 4;
    let mut head = record(b"INDX", 60, &[(4, 60), (24, 1), (52, strings)]);
    head.extend(record(b"TAGX", 12, &[(4, end), (8, tags.len())]));
    for (tag, width) in tags {
        head.extend([*tag, *width, 1, 0, 0, 0, 0, 1]);
    }
    head.extend([0, 0, 0, 1]);

    let mut data = record(b"INDX", 60, &[(24, entries.len())]);
    let mut table = b"IDXT".to_vec();
    for (name, values) in entries {
        table.extend((data.len() as u16).to_be_bytes());
        data.push(name.len() as u8);
        data.extend(name.bytes());
        data.extend(tags.iter().map(|_| 1));
        data.extend(values.iter().map(|value| value | 0x80));
    }
    let start = (data.len() as u32).to_be_bytes();
    data[20..24].copy_from_slice(&start);
    data.extend(table);
    [head, data]
}

#[test]
fn reads_mobi_with_links_and_pictures() {
    let html = r##"<html><body><a filepos=0000000088>Go</a><img recindex="00001"/>
        <mbp:pagebreak/><p>Before</p>  <h1>Two</h1></body></html>"##;
    assert_eq!(html.find("<p>"), Some(88));
    let fields: [(usize, &[u8]); 6] = [
        (100, b"Ada"),
        (104, b"9783161484100"),
        (201, &[0, 0, 0, 0]),
        (503, "Größe".as_bytes()),
        (524, b"de"),
        (100, b"Second"),
    ];
    let header = mobi_header(1, &[(108, 2), (244, 3)], &fields);
    let [head, entries] = index(&[(1, 1), (3, 1), (4, 1)], &[("0", &[88, 0, 0])], 1);
    let records = [
        header,
        html.into(),
        b"png".to_vec(),
        head,
        entries,
        b"\x86Second".to_vec(),
    ];
    let book = open(database(&records), "a.mobi").unwrap();
    assert_eq!(
        (&*book.title, &*book.author, &*book.language, &*book.isbn),
        ("Größe", "Ada", "de", "9783161484100")
    );
    assert_eq!(book.cover.as_deref(), Some(&b"png"[..]));

    let section = text(&book).section(0).unwrap();
    assert_eq!(texts(&section), ["Go", "", "Before", "Two"]);
    assert!(section.blocks[2].page_break);
    assert_eq!(section.blocks[0].spans[0].style, Style::Link("#88".into()));
    let expected = Chapter {
        title: "Second".into(),
        depth: 0,
        target: "#88".into(),
    };
    assert_eq!(text(&book).contents, [expected]);
    assert_eq!(text(&book).follow("#88").unwrap().block, 2);
    let Kind::Image { path, .. } = &section.blocks[1].kind else {
        panic!("The picture is missing");
    };
    assert_eq!(text(&book).image(path).unwrap(), b"png");
    assert!(text(&book).image("00009").is_err());
}

#[test]
fn joins_the_files_of_azw3() {
    let frame =
        r#"<link rel="stylesheet" href="kindle:flow:0001?mime=text/css"/><b></b>"#;
    let first = r#"<p>One <a href="kindle:pos:fid:0001:off:0000000003">x</a></p>"#;
    let (second, css) = ("<p>Two</p>", "p { text-align: center }");
    let html = [frame, first, second].concat();
    let end = html.len();
    let flows = [(4, 12), (8, 2), (16, end), (20, end), (24, end + css.len())];

    let at = frame.len() - 4;
    let after = at + first.len();
    let files = index(
        &[(1, 1), (6, 2)],
        &[("SKEL0", &[2, 0, frame.len() as u8])],
        0,
    );
    let fragments = index(
        &[(6, 2)],
        &[
            (&at.to_string(), &[0, first.len() as u8]),
            (&after.to_string(), &[0, second.len() as u8]),
        ],
        0,
    );
    let numbers = [(36, 8), (108, 7), (192, 2), (252, 3), (248, 5)];
    let mut records = vec![
        mobi_header(1, &numbers, &[(527, b"rtl")]),
        [&html, css].concat().into(),
        record(b"FDST", 28, &flows),
    ];
    records.extend(files.into_iter().chain(fragments));

    let book = open(database(&records), "a.azw3").unwrap();
    assert!(book.right_to_left);
    let section = text(&book).section(0).unwrap();
    assert_eq!(texts(&section), ["One x", "Two"]);
    assert_eq!(section.blocks[1].align, Align::Center);
    let Style::Link(target) = &section.blocks[0].spans.last().unwrap().style else {
        panic!("The link is missing");
    };
    assert!(text(&book).follow(target).is_some());

    // The same after a book for old Kindles, which names the start of the new one.
    let old = [
        mobi_header(1, &[], &[(121, &[0, 0, 0, 2])]),
        b"Old".to_vec(),
    ];
    let both: Vec<_> = old.into_iter().chain(records).collect();
    let book = open(database(&both), "a.mobi").unwrap();
    assert_eq!(texts(&text(&book).section(0).unwrap()), ["One x", "Two"]);
}

#[test]
fn unpacks_mobi_text() {
    // "ab", then a pair that repeats it, then a space with a letter.
    let packed = b"ab\x80\x10\x02++\xe3".to_vec();
    let book = open(database(&[mobi_header(2, &[], &[]), packed]), "a.mobi").unwrap();
    assert_eq!(texts(&text(&book).section(0).unwrap()), ["ababa++ c"]);

    // Every byte is a code. The highest one means the first phrase.
    let mut codes = record(b"HUFF", 24 + 1024 + 256, &[(8, 24), (12, 1048)]);
    for byte in 0..256 {
        codes[24 + byte * 4..][..4].copy_from_slice(&(0xff88u32).to_be_bytes());
    }
    let phrases = |second: &[u8]| {
        let mut record = record(b"CDIC", 16, &[(8, 2), (12, 1)]);
        record.extend([0, 4, 0, 8, 0x80, 2, b'H', b'i', 0, second.len() as u8]);
        record.extend(second);
        record
    };
    let open_packed = |second: &[u8]| {
        let header = mobi_header(17480, &[(112, 2), (116, 2)], &[]);
        let text = vec![0xff, 0xfe];
        let records = [header, text, codes.clone(), phrases(second)];
        open(database(&records), "a.mobi")
    };
    let book = open_packed(&[0xff, 0xff]).unwrap();
    assert_eq!(texts(&text(&book).section(0).unwrap()), ["HiHiHi"]);
    assert!(open_packed(&[0xfe]).is_err(), "A phrase contains itself");
}

#[test]
fn refuses_protected_kindle_books() {
    let header = mobi_header(1, &[(12, 2 << 16)], &[]);
    assert!(is_protected(database(&[header, b"x".to_vec()]), "a.azw"));
    assert!(is_protected(b"\xeaDRMION\xee...".to_vec(), "a.azw"));
    assert!(!is_protected(database(&[]), "a.azw"));
}

fn png(width: u32, height: u32) -> Vec<u8> {
    let image = RgbaImage::from_pixel(width, height, Rgba([200, 100, 50, 255]));
    let mut bytes = Cursor::new(Vec::new());
    DynamicImage::from(image)
        .write_to(&mut bytes, ImageFormat::Png)
        .unwrap();
    bytes.into_inner()
}

#[test]
fn tells_archives_apart_without_their_name() {
    let files = [
        ("META-INF/container.xml", "epub"),
        ("word/document.xml", "docx"),
        ("Momo.fb2", "fb2.zip"),
        ("p1.png", "cbz"),
    ];
    for (name, expected) in files {
        let bytes = archive(&[(name, &png(1, 1))]);
        assert_eq!(ending(bytes).unwrap(), expected);
    }
    assert!(ending(archive(&[("notes.txt", b"x")])).is_err());
}

#[test]
fn reads_comics_in_natural_order() {
    let (one, two) = (png(20, 10), png(40, 10));
    let info = "<ComicInfo><Title>Salt</Title><Writer>Ada</Writer>
        <Manga>YesAndRightToLeft</Manga></ComicInfo>";
    let files: [(&str, &[u8]); 6] = [
        ("p10.png", b"broken"),
        ("P9.PNG", &two),
        ("p1.png", &one),
        ("ComicInfo.xml", info.as_bytes()),
        ("__MACOSX/p2.png", b""),
        (".p3.png", b""),
    ];
    let book = open(archive(&files), "a.cbz").unwrap();
    assert_eq!((&*book.title, &*book.author), ("Salt", "Ada"));
    assert!(book.right_to_left);
    assert_eq!(book.cover.as_ref(), Some(&one));

    let pages = pages(&book);
    assert_eq!(pages.count(), 3);
    assert_eq!(pages.size(1).unwrap(), (40.0, 10.0));
    assert_eq!(pages.render(1, 20).unwrap().dimensions(), (20, 5));
    assert_eq!(pages.render(1, 80).unwrap().dimensions(), (40, 10));
    assert_eq!(
        pages.render(0, 5).unwrap()[(0, 0)],
        Rgba([200, 100, 50, 255])
    );
    assert!(pages.render(2, 20).is_err());
    assert!(pages.render(3, 20).is_err());
}

#[test]
fn refuses_pictures_that_are_too_large() {
    let mut huge = png(1, 1);
    huge[16..24].copy_from_slice(&[0, 0, 0x40, 0, 0, 0, 0x40, 0]);
    let checksum = crc32(&huge[12..29]).to_be_bytes();
    huge[29..33].copy_from_slice(&checksum);
    let error = picture(&huge, 100).unwrap_err();
    assert_eq!(error.to_string(), "The picture is too large");
}

fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(u32::MAX, |sum, byte| {
        (0..8).fold(sum ^ u32::from(*byte), |sum, _| {
            sum >> 1 ^ if sum & 1 == 1 { 0xedb8_8320 } else { 0 }
        })
    })
}

/// A PDF with two pages of 200 by 100 points. `more` are objects from number 6 on.
fn pdf(drawing: &str, resources: &str, more: &[&str], trailer: &str) -> Vec<u8> {
    let page = |rotation| {
        format!(
            "<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 100]/Contents 5 0 R
            /Rotate {rotation}/Resources<</Font<</F<</Type/Font/Subtype/Type1
            /BaseFont/Helvetica>>>>{resources}>>>>"
        )
    };
    let content = format!("<</Length {}>>stream\n{drawing}\nendstream", drawing.len());
    let mut objects = vec![
        "<</Type/Catalog/Pages 2 0 R>>".into(),
        "<</Type/Pages/Count 2/Kids[3 0 R 4 0 R]>>".into(),
        page(0),
        page(90),
        content,
    ];
    objects.extend(more.iter().map(|it| it.to_string()));

    let mut file = "%PDF-1.7\n".to_string();
    let mut table = String::new();
    for (index, object) in objects.iter().enumerate() {
        table += &format!("{:010} 00000 n \n", file.len());
        file += &format!("{} 0 obj\n{object}\nendobj\n", index + 1);
    }
    let (start, count) = (file.len(), objects.len() + 1);
    file += &format!(
        "xref\n0 {count}\n0000000000 65535 f \n{table}trailer\n<</Size {count}
        /Root 1 0 R{trailer}>>\nstartxref\n{start}\n%%EOF"
    );
    file.into()
}

#[test]
fn draws_pdf_pages_and_reads_their_text() {
    let drawing = "1 0 0 rg 0 0 100 50 re f 0 g BT /F 10 Tf 20 80 Td (Hel) Tj (lo) Tj
        40 0 Td (world) Tj -40 -12 Td (Momo) Tj ET";
    let bytes = pdf(
        drawing,
        "",
        &[],
        "/Info<</Title(Salt)/Author<FEFF00C400640061>>>",
    );
    let book = open(bytes, "a.pdf").unwrap();
    assert_eq!((&*book.title, &*book.author), ("Salt", "Äda"));

    let pages = pages(&book);
    assert_eq!(pages.count(), 2);
    assert_eq!(pages.size(0).unwrap(), (200.0, 100.0));
    assert_eq!(pages.size(1).unwrap(), (100.0, 200.0));
    assert_eq!(pages.text(0).unwrap(), "Hello world\nMomo");
    assert_eq!(pages.text(1).unwrap(), "Hello world\nMomo");
    assert!(pages.text(2).is_err());

    let image = pages.render(0, 333).unwrap();
    assert_eq!(image.dimensions(), (333, 167));
    assert_eq!(image[(20, 150)], Rgba([255, 0, 0, 255]));
    assert_eq!(image[(300, 150)], Rgba([255; 4]));
    assert_eq!(pages.render(1, 100).unwrap().dimensions(), (100, 200));
    assert!(pages.render(0, 0).is_err());
    assert!(pages.render(0, 20_000).is_err());
    let cover = picture(&pages.cover().unwrap(), 200).unwrap();
    assert_eq!(cover.dimensions(), (200, 100));

    let position = pages.position(1);
    let json = serde_json::to_string(&position).unwrap();
    assert_eq!(json, r#"{"page":1,"pages":2}"#);
    assert_eq!(pages.find(&position), 1);
    let find = |page, pages_then| {
        pages.find(&PagePosition {
            page,
            pages: pages_then,
        })
    };
    assert_eq!((find(319, 320), find(9, 0), find(usize::MAX, 1)), (1, 1, 1));
}

#[test]
fn refuses_huge_pictures_wherever_a_pdf_hides_them() {
    let image = "<</Subtype/Image/Width 60000/Height 60000/BitsPerComponent 1
        /ColorSpace/DeviceGray/Length 1>>stream\nx\nendstream";
    let pattern = "<</PatternType 1/PaintType 1/TilingType 1/BBox[0 0 9 9]/XStep 9
        /YStep 9/Resources<</XObject<</I 6 0 R>>>>/Length 5>>stream\n/I Do\nendstream";
    // Says it is small, but its data says 65,536 by 65,536.
    let data = "\0\0\0\0\x30\0\x01\0\0\0\x13\0\x01\0\0\0\x01\0\0\0\0\0\0\0\0\0\0\0\0\0";
    let lying = format!(
        "<</Subtype/Image/Width 1/Height 1/BitsPerComponent 1/ColorSpace/DeviceGray
        /Filter/JBIG2Decode/Length {}>>stream\n{data}\nendstream",
        data.len()
    );
    let resources = "/XObject<</I 6 0 R/L 8 0 R>>/Pattern<</P 7 0 R>>";
    let inline = "BI /W 60000 /H 60000 /BPC 1 /CS /G ID x EI";
    let tiles = "/Pattern cs /P scn 0 0 50 50 re f";
    for drawing in ["/I Do", tiles, inline, "/L Do"] {
        let bytes = pdf(drawing, resources, &[image, pattern, &lying], "");
        let book = open(bytes, "a.pdf").unwrap();
        let error = pages(&book).render(0, 100).unwrap_err();
        assert_eq!(
            error.to_string(),
            "A picture on the page is too large",
            "{drawing}"
        );
    }
}

#[test]
fn gives_up_on_pdf_pages_that_draw_without_end() {
    let forms: Vec<String> = (7..37)
        .map(|next| {
            format!(
                "<</Subtype/Form/BBox[0 0 9 9]/Resources<</XObject<</F {next} 0 R>>>>
                /Length 11>>stream\n/F Do /F Do\nendstream"
            )
        })
        .collect();
    let forms: Vec<&str> = forms.iter().map(String::as_str).collect();
    let bytes = pdf("/F Do", "/XObject<</F 6 0 R>>", &forms, "");
    let book = open(bytes, "a.pdf").unwrap();
    assert!(pages(&book).render(0, 100).is_err());
    assert!(pages(&book).text(0).is_err());

    // A letter that is drawn by writing itself twice.
    let writing = "<</Length 28>>stream\n9 0 d0 BT /T 9 Tf (aa) Tj ET\nendstream";
    let form = writing.replace(
        "<<",
        "<</Subtype/Form/BBox[0 0 99 99]/Resources<</Font<</T 7 0 R>>>>",
    );
    let font = "<</Type/Font/Subtype/Type3/FontBBox[0 0 9 9]/FontMatrix[.1 0 0 .1 0 0]
        /FirstChar 97/LastChar 97/Widths[9]/Encoding<</Differences[97/a]>>
        /CharProcs<</a 8 0 R>>>>";
    let more = [&*form, font, writing];
    let bytes = pdf("/F Do", "/XObject<</F 6 0 R>>", &more, "");
    let book = open(bytes, "a.pdf").unwrap();
    assert!(pages(&book).render(0, 100).is_err());
}

#[test]
fn refuses_pdfs_that_need_a_password() {
    let user = "00".repeat(32);
    let encryption = format!(
        "/ID[<00><00>]/Encrypt<</Filter/Standard/V 1/R 2/P -4/O<{user}>/U<{user}>>>"
    );
    assert!(is_protected(pdf("", "", &[], &encryption), "a.pdf"));
    let shop = "/ID[<00><00>]/Encrypt<</Filter/EBX_HANDLER/V 4>>";
    assert!(is_protected(pdf("", "", &[], shop), "a.pdf"));
}

#[test]
fn books_can_be_read_on_another_thread() {
    fn check<T: Send + Sync>() {}
    check::<Book>();
}
