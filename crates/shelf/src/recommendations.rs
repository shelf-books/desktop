// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

//! Books the user could read next, each with the reason. See `Catalogue::recommend`.

use crate::{
    covers::Covers,
    library_view::{LibraryView, Message},
    places::Found,
    texts::TEXTS,
};
use anyhow::Result;
use gpui::{Context, SharedString, Window};
use library::{Change, Own, Reason, Shelf};
use serde_json::json;

/// Where the sidebar opens them. No shelf or list has this name.
pub const FOR_YOU: &str = "for you";
const SHOWN: usize = 60;

pub fn recommended(covers: &Covers, own: &[Own], shelf: &Shelf, query: &str) -> Found {
    let catalogue = &covers.catalogue;
    let suggestions = match catalogue.recommend(own, TEXTS.language, SHOWN) {
        Ok(suggestions) => suggestions,
        Err(error) => return error.into(),
    };
    let reasons = suggestions.iter().map(|suggestion| {
        let item = format!("work:{}", suggestion.book.id);
        (item, sentence(&suggestion.reason))
    });
    let reasons = reasons.collect();
    let books = suggestions.into_iter().map(|it| it.book).collect();
    let shelf = Shelf::of_catalogue(books, shelf);
    Found {
        shown: shelf.search(query),
        shelf: shelf.into(),
        reasons,
        ..Found::default()
    }
}

fn sentence(reason: &Reason) -> SharedString {
    let like = TEXTS.like;
    let text = match reason {
        Reason::Next { series, after } => {
            format!("{series}: {} {after}", TEXTS.next_after)
        }
        Reason::Alike { to, topics } if topics.is_empty() => format!("{like} {to}"),
        Reason::Alike { to, topics } => format!("{like} {to}: {}", topics.join(", ")),
        Reason::Joins { one, other } => {
            let part = |(title, topic): &(String, String)| {
                format!("{topic} {} {title}", TEXTS.as_in)
            };
            format!("{}, {}", part(one), part(other))
        }
    };
    text.into()
}

impl LibraryView {
    /// Never suggests the chosen book again. It does not get into the library.
    pub fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.chosen.clone() else {
            return;
        };
        let set = json!({ "dismissed": true });
        let change = Change {
            item,
            set: set.as_object().cloned().unwrap_or_default(),
            time: None,
        };
        self.edit(window, cx, |library| -> Result<()> {
            library.change(vec![change])
        });
        self.close_details(window, cx);
        self.show_for_a_moment(Message::Dismissed, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        catalogue::tests::put_catalogue,
        library_view::tests::{open, titles, wait},
    };
    use gpui::TestAppContext;

    #[gpui::test]
    fn says_why_and_forgets_what_is_not_wanted(cx: &mut TestAppContext) {
        let (folder, view, mut cx) = open([], cx);
        let cx = &mut cx;
        put_catalogue(folder.path(), &view, cx);
        view.update(cx, |view, cx| view.open_place(FOR_YOU.into(), cx));
        wait(&view, cx, |view| view.visit.place == FOR_YOU);

        let first = "Harry Potter and the Philosopher's Stone";
        let set = json!({ "title": first, "author": "J. K. Rowling",
            "language": "en", "shelf": "Read", "rating": 5 });
        view.update_in(cx, |view, window, cx| {
            let covers = view.covers.as_ref().unwrap();
            let found = covers.catalogue.search(first).unwrap();
            let change = Change {
                item: format!("work:{}", found[0].id),
                set: set.as_object().unwrap().clone(),
                time: None,
            };
            view.edit(window, cx, |library| library.change(vec![change]));
        });
        let next = "Harry Potter and the Chamber of Secrets";
        wait(&view, cx, |view| titles(view).contains(&next));
        view.update_in(cx, |view, window, cx| view.choose(0, window, cx));
        wait(&view, cx, |view| view.details.is_some());
        let reason = view.read_with(cx, |view, _| view.facts().reason);
        assert!(reason.unwrap().contains(first));

        view.update_in(cx, LibraryView::dismiss);
        wait(&view, cx, |view| !titles(view).contains(&next));
        assert_eq!(view.read_with(cx, |view, _| view.newest.books.len()), 1);
        cx.simulate_keystrokes(secondary!("z"));
        wait(&view, cx, |view| titles(view).contains(&next));
    }
}
