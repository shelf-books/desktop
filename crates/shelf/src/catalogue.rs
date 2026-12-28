// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

//! The books of shlf.bid in the window: what is known about one, and the download of all.

use crate::{
    details::{Details, Facts, date_text, labelled},
    library_view::{LibraryView, Message},
    settings::{note, row, section, text_button},
    texts::TEXTS,
    theme::{SERIF, Theme},
};
use gpui::{Context, Div, Role, Stateful, Task, Window, div, prelude::*, px};
use jiff::{civil::Date, tz::TimeZone};
use library::Tag;
use serde_json::{Map, Value, json};
use std::{sync::Arc, time::Duration};

/// Where the sidebar opens the catalogue. No shelf or list has this name.
pub const CATALOGUE: &str = "catalogue";
const SHORT_DESCRIPTION: usize = 8;
const FEW_EDITIONS: usize = 5;
/// Books that shlf.bid is asked about before the next pause.
const ASKED_AT_ONCE: usize = 4;
const READ_AT_ONCE: usize = 500;
const PAUSE: Duration = Duration::from_millis(400);

/// Stops when it is dropped.
pub struct Download {
    percent: u64,
    _task: Task<()>,
}

impl LibraryView {
    /// The fields of a book that is only in the catalogue.
    pub fn found_fields(&self, item: &str) -> Option<Map<String, Value>> {
        // These are still in the library, with all their fields.
        if self.visit.is_removed() {
            return None;
        }
        let details = self.details.iter().filter(|it| it.is_new);
        if let Some(details) = details.into_iter().find(|it| it.item == item) {
            return Some(details.fields().clone());
        }
        if let Some((_, fields)) = self.offered.as_ref().filter(|it| it.0 == item) {
            return Some(fields.clone());
        }
        if !self.visit.is_catalogue() {
            return None;
        }
        let book = self.shelf.books.iter().find(|book| book.item == item)?;
        let fields = json!({
            "title": book.title, "author": book.author, "language": book.language,
        });
        fields.as_object().cloned()
    }

    /// Asks the catalogue about all books of the library it was not asked about yet, so
    /// that they have series, tags and so on.
    pub fn learn_about_books(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.newest.books.len();
        let is_done = self.learned == count || self.learning.is_some();
        let Some(covers) = self.covers.clone().filter(|_| !is_done) else {
            return;
        };
        self.learned = count;
        let librarian = self.librarian.clone();
        self.learning = Some(cx.spawn_in(window, async move |view, cx| {
            let unknown = librarian.ask(|library| library.unknown(TEXTS.language));
            let mut unknown = unknown.await.unwrap_or_default();
            let is_offline = covers.catalogue.is_offline();
            let at_once = if is_offline {
                READ_AT_ONCE
            } else {
                ASKED_AT_ONCE
            };
            let mut tags = Arc::default();
            if !unknown.is_empty() {
                let covers = covers.clone();
                let ask = async move { covers.catalogue.tags(TEXTS.language) };
                match cx.background_spawn(ask).await {
                    Ok(found) => tags = Arc::new(found),
                    // Without internet, the next start asks again.
                    Err(_) => unknown.clear(),
                }
            }
            for (number, some) in unknown.chunks(at_once).enumerate() {
                let (covers, tags, some) = (covers.clone(), tags.clone(), some.to_vec());
                let ask = async move {
                    let about = |&id: &u32| {
                        let about = covers.catalogue.about(id, TEXTS.language, &tags);
                        Some((id, about.ok()?))
                    };
                    some.iter().map_while(about).collect::<Vec<_>>()
                };
                let answers = cx.background_spawn(ask).await;
                let is_broken = answers.is_empty();
                let learn =
                    librarian.ask(move |library| library.learn(TEXTS.language, &answers));
                if learn.await.is_err() || is_broken {
                    break;
                }
                // Each time reads the whole library again.
                if number % 25 == 24 {
                    view.update_in(cx, LibraryView::reload).ok();
                }
                if !is_offline {
                    cx.background_executor().timer(PAUSE).await;
                }
            }
            view.update(cx, |view, _| view.learning = None).ok();
            if !unknown.is_empty() {
                view.update_in(cx, LibraryView::reload).ok();
            }
        }));
    }

    /// What is known about the book whose details are shown, with links to more.
    pub fn facts(&self) -> Facts {
        let Some(details) = &self.details else {
            return Facts::default();
        };
        let work = &details.work;
        let mut books = self.newest.books.iter();
        let book = books.find(|it| !details.is_new && it.item == details.item);
        let number = |value: &Value| value.as_i64().unwrap_or(0);
        let first = [&work["first_published"], &work["year"]].map(number);
        let first = first.into_iter().find(|it| *it > 0).unwrap_or(0);
        let own = book.map_or((0, 0), |it| (it.year, it.pages));
        let or = |own: i64, other: i64| if own > 0 { own } else { other };
        let year = or(own.0, first);
        let pages = or(own.1, number(&work["pages"]));
        // Until the catalogue was asked about it.
        let has_own_series = details.fields().contains_key("series");
        let book = book
            .filter(|it| has_own_series || !it.tags.is_empty() || !it.series.is_empty());
        let tag = |slug: &str, label: &str| {
            let known = self.newest.tags.get(slug).cloned();
            known.unwrap_or_else(|| Tag {
                slug: slug.into(),
                label: label.into(),
                category: "theme".into(),
            })
        };
        let string = |value: &Value| value.as_str().unwrap_or_default().to_owned();
        let series = &work["series"];
        let (series_name, volume, tags) = match book {
            Some(book) => {
                let tags = book.tags.iter().map(|slug| tag(slug, slug)).collect();
                (book.series.clone(), book.volume, tags)
            }
            None => {
                let tags = work["tags"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|it| tag(&string(&it["slug"]), &string(&it["label"])));
                let is_kept =
                    |tag: &Tag| !details.has_hidden(&format!("tag:{}", tag.slug));
                let volume = series["position"].as_i64().unwrap_or(0);
                (
                    string(&series["name"]),
                    volume,
                    tags.filter(is_kept).collect(),
                )
            }
        };
        let id = |value: &Value| value["id"].as_u64().and_then(|it| it.try_into().ok());
        let is_same = series["name"] == series_name.as_str();
        let authors = work["authors"].as_array().into_iter().flatten();
        let authors = authors.map(|it| (string(&it["name"]), id(it))).collect();
        let language = match details.text("language") {
            "" => string(&work["language"]),
            language => language.to_owned(),
        };
        Facts {
            series_id: is_same.then(|| id(series)).flatten(),
            series: series_name,
            volume,
            year,
            pages,
            tags,
            author_ids: authors,
            reason: self.reasons.get(&details.item).cloned(),
            language,
        }
    }

    /// Asks the catalogue about the book whose details are shown.
    pub fn load_work(&self, cx: &mut Context<Self>) {
        let (Some(covers), Some(details)) = (self.covers.clone(), &self.details) else {
            return;
        };
        let item = details.item.clone();
        let Some(id) = item.strip_prefix("work:").and_then(|id| id.parse().ok()) else {
            return;
        };
        let language = details.text("language").split('-').next();
        let language = language.filter(|it| !it.is_empty());
        let language = language.unwrap_or(TEXTS.language).to_owned();
        cx.spawn(async move |view, cx| {
            let load = async move { covers.catalogue.work(id, &language) };
            // Without internet, the details stay as they are.
            let Ok(work) = cx.background_spawn(load).await else {
                return;
            };
            view.update(cx, |view, cx| {
                let details = view.details.as_mut().filter(|it| it.item == item);
                if let Some(details) = details {
                    details.work = work;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    pub fn catalogue_section(&self, theme: Theme, cx: &Context<Self>) -> Stateful<Div> {
        let release = self.covers.as_ref().and_then(|it| it.catalogue.release());
        let button = |id, label| text_button(theme, id, label);
        let row = match (&self.settings.download, release) {
            (Some(download), _) => {
                let stop = button("stop download", TEXTS.stop);
                let stop = stop.on_click(cx.listener(|view, _, _, cx| {
                    view.settings.download = None;
                    cx.notify();
                }));
                let text = format!("{}: {} %", TEXTS.downloading, download.percent);
                row(text).child(stop)
            }
            (None, release) => {
                let label = match release {
                    Some(_) => TEXTS.update,
                    None => TEXTS.download,
                };
                let text = match &release {
                    Some(day) => format!("{} {}", TEXTS.catalogue_of, day_text(day)),
                    None => TEXTS.catalogue_online.into(),
                };
                let download = button("download", label);
                let download = download.on_click(cx.listener(|view, _, window, cx| {
                    view.download_catalogue(window, cx);
                }));
                let delete = release.map(|_| {
                    let delete = button("delete catalogue", TEXTS.delete);
                    delete.on_click(cx.listener(|view, _, window, cx| {
                        view.delete_catalogue(window, cx);
                    }))
                });
                row(text).child(download).children(delete)
            }
        };
        section(theme, icon!("search"), TEXTS.catalogue)
            .child(row)
            .child(note(theme, TEXTS.catalogue_note))
    }

    fn download_catalogue(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(covers) = self.covers.clone() else {
            return;
        };
        self.message = None;
        let (sender, mut progress) = futures::channel::mpsc::unbounded();
        let work = cx.background_spawn(async move {
            // Fails as soon as nobody listens any more, which stops the download.
            covers.catalogue.download(&|done, all| {
                let percent = 100 * done / all.max(1);
                Ok(sender.unbounded_send(percent)?)
            })
        });
        let task = cx.spawn_in(window, async move |view, cx| {
            while let Ok(percent) = progress.recv().await {
                view.update(cx, |view, cx| {
                    let download = view.settings.download.as_mut();
                    if let Some(download) = download.filter(|it| it.percent != percent) {
                        download.percent = percent;
                        cx.notify();
                    }
                })
                .ok();
            }
            let result = work.await;
            view.update(cx, |view, cx| {
                view.settings.download = None;
                match result {
                    Ok(()) => {
                        let message = Message::Done(TEXTS.downloaded.into());
                        view.show_for_a_moment(message, cx);
                        view.show_books(cx);
                    }
                    Err(error) => view.fail(&error, cx),
                }
            })
            .ok();
        });
        let percent = 0;
        self.settings.download = Some(Download {
            percent,
            _task: task,
        });
        cx.notify();
    }

    fn delete_catalogue(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(covers) = self.covers.clone() else {
            return;
        };
        let work = cx.background_spawn(async move { covers.catalogue.remove() });
        self.after(work, window, cx, |view, (), _, cx| view.show_books(cx));
    }
}

/// Of a release, like 2026-12-27.
fn day_text(release: &str) -> String {
    let day = release.parse::<Date>().ok();
    let day = day.and_then(|day| day.to_zoned_datetime(TimeZone::system()).ok());
    match day {
        Some(day) => date_text(day.timestamp().as_millisecond()),
        None => release.into(),
    }
}

impl Details {
    /// What the catalogue knows about the book.
    pub fn about(&self, theme: Theme, cx: &Context<LibraryView>) -> Option<Div> {
        self.work.as_object()?;
        let rows = [
            (TEXTS.original_title, string(&self.work["original_title"])),
            (TEXTS.translators, joined(texts(&self.work["translators"]))),
            (TEXTS.readers_rating, rating_text(&self.work["stats"])),
        ];
        let rows = rows.into_iter().filter_map(|(label, text)| {
            let text = text?;
            let id = format!("{label}: {text}");
            let row = labelled(
                theme,
                label,
                div().px(px(10.0)).py_1().min_w_0().child(text),
            );
            let row = row.items_baseline().id(id.clone());
            Some(row.role(Role::Paragraph).aria_label(id))
        });

        let description = self.work["description"]["text"].as_str();
        // The stars of Markdown.
        let description = description.map(|text| text.replace('*', ""));
        let description = description.map(|text| {
            div()
                .id("description")
                .role(Role::Paragraph)
                .aria_label(text.clone())
                .pb_3()
                .when(!self.is_work_open, |it| {
                    it.line_clamp(SHORT_DESCRIPTION).text_ellipsis()
                })
                .child(text)
        });
        let editions = self.work["editions"].as_array();
        let editions = editions.map(Vec::as_slice).unwrap_or_default();
        let shown = match self.is_work_open {
            true => editions,
            false => &editions[..editions.len().min(FEW_EDITIONS)],
        };
        let editions_heading = (!editions.is_empty()).then(|| {
            let text = format!("{} ({})", TEXTS.editions, editions.len());
            heading(text).pt_5()
        });
        let shown = shown.iter().enumerate();
        let shown = shown.map(|(number, edition)| edition_row(theme, number, edition));

        let toggle = match self.is_work_open {
            true => TEXTS.show_less,
            false => TEXTS.show_all,
        };
        let toggle = text_button(theme, "whole description", toggle)
            .aria_expanded(self.is_work_open)
            .on_click(cx.listener(|view, _, _, cx| {
                if let Some(details) = &mut view.details {
                    details.is_work_open = !details.is_work_open;
                }
                cx.notify();
            }));
        let address = format!(
            "https://shlf.bid/book/{}/{}",
            self.work["id"],
            self.work["language"].as_str().unwrap_or("en")
        );
        let website = text_button(theme, "website", TEXTS.on_website)
            .role(Role::Link)
            .on_click(move |_, _, cx| cx.open_url(&address));
        let buttons = div().pt_3().ml(px(-10.0)).flex().flex_wrap();
        Some(
            div()
                .child(heading(TEXTS.about_book.into()).pt_7().pb_2())
                .children(description)
                .children(rows)
                .children(editions_heading)
                .children(shown)
                .child(buttons.child(toggle).child(website)),
        )
    }
}

fn heading(text: String) -> Stateful<Div> {
    div()
        .id(text.clone())
        .role(Role::Heading)
        .aria_label(text.clone())
        .font_family(SERIF)
        .text_lg()
        .child(text)
}

/// The publisher and year, and below them what else sets an edition apart.
fn edition_row(theme: Theme, number_in_list: usize, edition: &Value) -> Stateful<Div> {
    let year = number(&edition["year"]);
    let first = joined(string(&edition["publisher"]).into_iter().chain(year));
    let formats = texts(&edition["formats"]).map(|format| TEXTS.format(&format));
    let pages = number(&edition["pages"]).map(|it| format!("{it} {}", TEXTS.pages));
    let isbn = string(&edition["isbn"]).map(|it| format!("ISBN {it}"));
    let second = joined(formats.chain(pages).chain(isbn));
    let label = joined(first.clone().into_iter().chain(second.clone()));
    let second = second.map(|text| div().text_xs().text_color(theme.muted).child(text));
    div()
        .id(("edition", number_in_list))
        .role(Role::Paragraph)
        .aria_label(label.unwrap_or_default())
        .py_2()
        .border_b_1()
        .border_color(theme.hairline())
        .children(first)
        .children(second)
}

fn string(value: &Value) -> Option<String> {
    Some(value.as_str()?.to_owned())
}

fn number(value: &Value) -> Option<String> {
    Some(value.as_i64()?.to_string())
}

fn texts(list: &Value) -> impl Iterator<Item = String> {
    list.as_array().into_iter().flatten().filter_map(string)
}

fn joined(texts: impl Iterator<Item = String>) -> Option<String> {
    let text = texts.collect::<Vec<_>>().join(", ");
    (!text.is_empty()).then_some(text)
}

fn rating_text(stats: &Value) -> Option<String> {
    let rating = stats["rating"].as_f64()?;
    Some(format!("{rating:.1} / 5 ({})", stats["ratings"]))
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::library_view::tests::{open, wait};
    use gpui::{Entity, TestAppContext, VisualTestContext};
    use std::{fs, path::Path, time::Duration};

    const BOOKS: &[u8] = include_bytes!("../../library/tests/catalogue/books.bin");

    pub fn has_catalogue(view: &LibraryView) -> bool {
        let covers = view.covers.as_ref();
        covers.is_some_and(|it| it.catalogue.is_offline())
    }

    /// As if it had been downloaded.
    pub fn put_catalogue(
        folder: &Path,
        view: &Entity<LibraryView>,
        cx: &mut VisualTestContext,
    ) {
        let folder = folder.join("data/catalogue/catalogue-2026-11-05");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("books.bin"), BOOKS).unwrap();
        let index = json!({
            "format": 3, "release": "2026-11-05", "size": BOOKS.len(), "sha256": "",
            "parts": ["books.bin"],
        });
        fs::write(folder.join("books.json"), index.to_string()).unwrap();
        // Nothing of this test may ask shlf.bid.
        view.update_in(cx, LibraryView::switch_online);
        view.update_in(cx, LibraryView::open_covers);
        wait(view, cx, has_catalogue);
    }

    fn item(folder: &Path, item: &str) -> Value {
        let folders = crate::folders::Folders::inside(folder);
        folders.open().unwrap().store.item(item).unwrap().into()
    }

    #[gpui::test]
    fn finds_a_book_in_the_catalogue_and_adds_it(cx: &mut TestAppContext) {
        let (folder, view, mut cx) = open(["Momo"], cx);
        let cx = &mut cx;
        put_catalogue(folder.path(), &view, cx);

        cx.simulate_input("dune");
        wait(&view, cx, |view| view.shown.is_empty());
        view.update(cx, |view, cx| view.open_place(CATALOGUE.into(), cx));
        wait(&view, cx, |view| !view.shown.is_empty());
        cx.simulate_keystrokes("enter down");
        wait(&view, cx, |view| {
            let details = view.details.as_ref();
            details.is_some_and(|it| it.is_new && it.work["title"] == "Dune")
        });
        let book = view.read_with(cx, |view, _| view.chosen.clone().unwrap());

        cx.simulate_keystrokes("delete");
        assert_eq!(item(folder.path(), &book), json!({}), "nothing to remove");
        let want = json!({ "shelf": "Want" });
        view.update_in(cx, |view, window, cx| view.change(want, window, cx));
        wait(&view, cx, |view| {
            view.details.as_ref().is_some_and(|it| !it.is_new)
                && view.shelf.books[view.shown[0]].shelf == "Want"
        });

        let saved = item(folder.path(), &book);
        assert_eq!(saved["title"], "Dune");
        assert_eq!(saved["shelf"], "Want");
        assert!(saved["added"].is_i64());
        cx.simulate_keystrokes(secondary!("z"));
        wait(&view, cx, |view| {
            view.details.as_ref().is_some_and(|it| it.is_new)
        });
    }

    #[gpui::test]
    fn deletes_the_catalogue(cx: &mut TestAppContext) {
        let (folder, view, mut cx) = open([], cx);
        let cx = &mut cx;
        put_catalogue(folder.path(), &view, cx);

        view.update_in(cx, LibraryView::delete_catalogue);

        wait(&view, cx, |view| !has_catalogue(view));
        assert!(!folder.path().join("data/catalogue").exists());
    }

    #[gpui::test]
    fn says_why_it_cannot_search_without_internet(cx: &mut TestAppContext) {
        let (_folder, view, mut cx) = open([], cx);
        let cx = &mut cx;
        view.update_in(cx, LibraryView::switch_online);
        view.update(cx, |view, cx| view.open_place(CATALOGUE.into(), cx));
        cx.advance_clock(Duration::from_secs(1));
        wait(&view, cx, |view| {
            matches!(view.message, Some(Message::Failed(_)))
        });
    }
}
