// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

//! What the app does by itself: it takes new books from watched folders and makes
//! backups.

use crate::{
    covers::Covers,
    details::{labelled, time_text},
    folders::Folders,
    library_view::{LibraryView, Message},
    settings::{Settings, note, row, section, text_button},
    texts::TEXTS,
    theme::Theme,
};
use anyhow::{Context as _, Result};
use gpui::{Context, Div, Role, Stateful, Task, Window, div, prelude::*, px};
use jiff::{ZonedDateTime, tz::TimeZone};
use library::{Backup, SETTLED, Watch};
use serde::{Deserialize, Serialize};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

const PAUSE: Duration = Duration::from_secs(60);
/// After a backup that failed, such as on a full disk.
const RETRY: Duration = Duration::from_secs(60 * 60);
const SHOWN: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Every {
    Never,
    Day,
    Week,
    Month,
}

impl Every {
    fn days(self) -> i32 {
        match self {
            Every::Never => i32::MAX,
            Every::Day => 1,
            Every::Week => 7,
            Every::Month => 30,
        }
    }
}

#[derive(Default)]
pub struct Keeper {
    next: Option<Task<()>>,
    /// Held during a round, so there is only one.
    watch: Arc<Mutex<Watch>>,
    last: Round,
    is_backup_wanted: bool,
    has_failed: Option<Instant>,
    are_all_shown: bool,
}

/// What a round found.
#[derive(Default)]
struct Round {
    has_added: bool,
    is_waiting: bool,
    missing: Vec<PathBuf>,
    unreadable: Vec<String>,
    /// Why no new books can be added.
    problem: Option<String>,
    backups: Vec<Backup>,
    has_backed_up: bool,
    /// Why there are no backups, and whether one was tried.
    backup_problem: Option<(String, bool)>,
}

/// Whether a backup is made even if the last one is new, or not even if it is old.
#[derive(Clone, Copy, PartialEq)]
enum Now {
    Always,
    IfDue,
    Never,
}

impl Round {
    fn new(
        folders: &Folders,
        covers: &Covers,
        settings: &Settings,
        watch: (&mut Watch, Instant),
        now: Now,
    ) -> Round {
        let mut round = Round::default();
        if !settings.watched.is_empty()
            && let Err(error) = round.look(folders, covers, settings, watch)
        {
            round.problem = Some(format!("{}: {error:#}", TEXTS.failed));
        }
        let mut is_tried = false;
        let result = round.back_up(folders, settings.backup_every, now, &mut is_tried);
        let problem = result.err().map(|error| (format!("{error:#}"), is_tried));
        round.backup_problem = problem;
        round
    }

    fn look(
        &mut self,
        folders: &Folders,
        covers: &Covers,
        settings: &Settings,
        watch: (&mut Watch, Instant),
    ) -> Result<()> {
        let (watch, now) = watch;
        let missing = settings.watched.iter().filter(|folder| !folder.is_dir());
        self.missing = missing.cloned().collect();
        let find = |isbn: &str, title: &str, author: &str| {
            covers.catalogue.find(isbn, title, author)
        };
        let looked = folders.open()?.look(&settings.watched, watch, now, &find)?;
        let names = looked.unreadable.iter().filter_map(|path| path.file_name());
        self.unreadable = names.map(|name| name.display().to_string()).collect();
        self.has_added = looked.added > 0;
        self.is_waiting = looked.is_waiting;
        Ok(())
    }

    fn back_up(
        &mut self,
        folders: &Folders,
        every: Every,
        now: Now,
        is_tried: &mut bool,
    ) -> Result<()> {
        let folder = folders.backups()?;
        let library = folders.open()?;
        self.backups = library.backups(&folder)?;
        let today = ZonedDateTime::now().date();
        let last = self.backups.iter().find(|backup| backup.is_own);
        let days = last.map(|last| (today - last.time.date()).get_days().abs());
        let is_due =
            every != Every::Never && days.is_none_or(|days| days >= every.days());
        if now == Now::Always || now == Now::IfDue && is_due {
            *is_tried = true;
            library.back_up(&folder)?;
            self.backups = library.backups(&folder)?;
            self.has_backed_up = true;
        }
        Ok(())
    }
}

impl LibraryView {
    /// Looks at the watched folders and backups after `wait`, and then again and again.
    pub fn keep_soon(
        &mut self,
        wait: Duration,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // It would disturb the measurement.
        if self.measurement.is_some() {
            return;
        }
        self.keeper.next = Some(cx.spawn_in(window, async move |view, cx| {
            cx.background_executor().timer(wait).await;
            view.update_in(cx, Self::keep).ok();
        }));
    }

    fn keep(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(covers) = self.covers.clone() else {
            return self.keep_soon(SETTLED, window, cx);
        };
        let has_failed = self.keeper.has_failed;
        let now = match has_failed.is_some_and(|failed| failed.elapsed() < RETRY) {
            _ if self.keeper.is_backup_wanted => Now::Always,
            true => Now::Never,
            false => Now::IfDue,
        };
        let (folders, watch) = (self.folders.clone(), self.keeper.watch.clone());
        let settings = self.settings.saved.clone();
        let time = cx.background_executor().now();
        let round = cx.background_spawn(async move {
            let mut watch = watch.lock().unwrap_or_else(PoisonError::into_inner);
            Round::new(&folders, &covers, &settings, (&mut watch, time), now)
        });
        self.keeper.next = Some(cx.spawn_in(window, async move |view, cx| {
            let round = round.await;
            view.update_in(cx, |view, window, cx| view.kept(round, window, cx))
                .ok();
        }));
    }

    fn kept(&mut self, round: Round, window: &mut Window, cx: &mut Context<Self>) {
        if round.has_added {
            self.reload(window, cx);
            self.sync_soon(window, cx);
        }
        let was_wanted = std::mem::take(&mut self.keeper.is_backup_wanted);
        if was_wanted {
            self.message = None;
        }
        if round.has_backed_up {
            self.keeper.has_failed = None;
            if was_wanted {
                let done = Message::Done(TEXTS.backed_up.into());
                self.show_for_a_moment(done, cx);
            }
        }
        if let Some((problem, is_tried)) = &round.backup_problem
            && (*is_tried || was_wanted)
        {
            self.keeper.has_failed = Some(Instant::now());
            self.show_problem(format!("{}: {problem}", TEXTS.backup), cx);
        }
        let wait = if round.is_waiting { SETTLED } else { PAUSE };
        self.keeper.last = round;
        self.keep_soon(wait, window, cx);
        cx.notify();
    }

    /// Changes the settings and looks at once whether that gives something to do.
    fn change_kept(
        &mut self,
        change: impl FnOnce(&mut Settings),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.keeper.has_failed = None;
        self.change_settings(change, window, cx, |view, window, cx| {
            view.keep_soon(Duration::ZERO, window, cx);
        });
    }

    fn back_up_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.keeper.is_backup_wanted = true;
        self.message = Some(Message::Working(TEXTS.backing_up.into()));
        self.keep(window, cx);
        cx.notify();
    }

    fn restore(&mut self, backup: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.message = Some(Message::Working(TEXTS.restoring.into()));
        cx.notify();
        let folders = self.folders.clone();
        // On the thread of the library, so no change of the user is lost.
        let restored = self.librarian.ask(move |library| {
            let copy = library.read_backup(&backup);
            let copy = copy.context(TEXTS.backup_damaged)?;
            library.restore(copy, &folders.backups()?)
        });
        self.after(restored, window, cx, |view, (), window, cx| {
            let done = Message::Done(TEXTS.restored.into());
            view.show_for_a_moment(done, cx);
            view.show_restored(window, cx);
        });
    }

    fn show_restored(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // What is shown there is from before, and it must not be saved again.
        self.close_comparison(cx);
        self.drop_details(cx);
        (self.chosen, self.place, self.several) = (None, None, None);
        self.selected.clear();
        self.forget_missing_covers();
        self.show_changes(window, cx);
        self.sync_soon(window, cx);
        self.keep_soon(Duration::ZERO, window, cx);
    }

    pub fn watched_section(&self, theme: Theme, cx: &Context<Self>) -> Stateful<Div> {
        let last = &self.keeper.last;
        let folders = self.settings.saved.watched.iter().map(|folder| {
            let path = folder.display().to_string();
            let label = format!("{}: {path}", TEXTS.stop);
            let stop = text_button(theme, label.clone(), TEXTS.stop).aria_label(label);
            let stopped = folder.clone();
            let stop = stop.on_click(cx.listener(move |view, _, window, cx| {
                // The button that had it is gone.
                window.focus(&view.settings.focus, cx);
                let change = |it: &mut Settings| it.watched.retain(|it| *it != stopped);
                view.change_kept(change, window, cx);
            }));
            let missing = last.missing.contains(folder);
            let missing = missing.then(|| note(theme, TEXTS.shared_missing));
            div().child(row(path).child(stop)).children(missing)
        });
        let choose = text_button(theme, "watched folder", TEXTS.choose_folder);
        let choose = choose.on_click(cx.listener(|view, _, window, cx| {
            view.ask_for_path(true, window, cx, Self::watch);
        }));
        let unreadable = (!last.unreadable.is_empty())
            .then(|| format!("{}: {}", TEXTS.not_added, last.unreadable.join(", ")));
        let problems = unreadable.into_iter().chain(last.problem.clone());
        section(theme, icon!("folder-down"), TEXTS.watched)
            .children(folders)
            .child(div().flex().ml(px(-10.0)).child(choose))
            .children(problems.map(|it| note(theme, it).role(Role::Alert).pb_2()))
            .child(note(theme, TEXTS.watched_note))
    }

    fn watch(&mut self, folder: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let change = |settings: &mut Settings| {
            if !settings.watched.contains(&folder) {
                settings.watched.push(folder);
            }
        };
        self.change_kept(change, window, cx);
    }

    pub fn backup_section(&self, theme: Theme, cx: &Context<Self>) -> Stateful<Div> {
        let (keeper, saved) = (&self.keeper, &self.settings.saved);
        let choices = [
            (Every::Never, TEXTS.never),
            (Every::Day, TEXTS.daily),
            (Every::Week, TEXTS.weekly),
            (Every::Month, TEXTS.monthly),
        ];
        let options = choices.map(|(every, label)| {
            let choice = theme.button(label, label, saved.backup_every == every);
            let choice = choice.role(Role::RadioButton).child(label);
            choice.on_click(cx.listener(move |view, _, window, cx| {
                view.change_kept(|it| it.backup_every = every, window, cx);
            }))
        });
        let choices = div().id("backup every").role(Role::RadioGroup).flex();
        let choices = choices
            .flex_wrap()
            .aria_label(TEXTS.how_often)
            .children(options);

        let change = text_button(theme, "backup folder", TEXTS.change_folder);
        let change = change.on_click(cx.listener(|view, _, window, cx| {
            view.ask_for_path(true, window, cx, |view, folder, window, cx| {
                view.change_kept(|it| it.backup_folder = Some(folder), window, cx);
            });
        }));
        let now = text_button(theme, "back up", TEXTS.back_up);
        let now = now.on_click(cx.listener(|view, _, window, cx| {
            view.back_up_now(window, cx);
        }));

        let backups = &keeper.last.backups;
        let shown = if keeper.are_all_shown {
            backups.len()
        } else {
            SHOWN
        };
        let rows = backups
            .iter()
            .take(shown)
            .map(|it| backup_row(it, theme, cx));
        let is_long = backups.len() > SHOWN;
        let more = if keeper.are_all_shown {
            TEXTS.show_less
        } else {
            TEXTS.show_all
        };
        let more = is_long.then(|| {
            text_button(theme, "all backups", more).on_click(cx.listener(
                |view, _, _, cx| {
                    view.keeper.are_all_shown ^= true;
                    cx.notify();
                },
            ))
        });

        let folder = saved.backup_folder.clone();
        let folder = folder.unwrap_or_else(|| self.folders.usual_backups());
        let problem = keeper.last.backup_problem.as_ref();
        let problem =
            problem.map(|(text, _)| note(theme, text.clone()).role(Role::Alert));
        let has_others = self.devices.has_others() || saved.shared_folder.is_some();
        section(theme, icon!("history"), TEXTS.backup)
            .child(row(folder.display().to_string()).child(change))
            .children(problem)
            .child(labelled(theme, TEXTS.how_often, choices))
            .children(rows)
            .child(div().flex().ml(px(-10.0)).child(now).children(more))
            .child(note(theme, TEXTS.backup_note))
            .children(has_others.then(|| note(theme, TEXTS.backup_devices).pt_2()))
    }
}

fn backup_row(backup: &Backup, theme: Theme, cx: &Context<LibraryView>) -> Div {
    let time = backup.time.to_zoned_datetime(TimeZone::system());
    let mut name = time_text(time.map_or(0, |it| it.timestamp().as_millisecond()));
    if !backup.is_own {
        name = format!("{name} ({})", TEXTS.other_computer);
    }
    let path = backup.path.clone();
    let label = format!("{}: {name}", TEXTS.restore);
    let restore = text_button(theme, path.display().to_string(), TEXTS.restore);
    let restore = restore.aria_label(label);
    row(name).child(restore.on_click(cx.listener(move |view, _, window, cx| {
        view.restore(path.clone(), window, cx);
    })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library_view::tests::{open, titles, wait};
    use gpui::{Entity, TestAppContext, VisualTestContext};
    use library::Library;
    use std::fs;

    /// Ends a round and waits until the next one is over.
    fn round(view: &Entity<LibraryView>, cx: &mut VisualTestContext) {
        view.update(cx, |view, _| view.keeper.last.backups.clear());
        cx.advance_clock(PAUSE);
        wait(view, cx, |view| !view.keeper.last.backups.is_empty());
    }

    #[gpui::test]
    fn adds_books_of_watched_folders(cx: &mut TestAppContext) {
        let (folder, view, mut cx) = open(["Emma"], cx);
        let cx = &mut cx;
        view.update_in(cx, LibraryView::switch_online);
        let watched = folder.path().join("watched");
        view.update_in(cx, |view, window, cx| {
            view.watch(watched.clone(), window, cx);
        });
        wait(&view, cx, |view| {
            view.keeper.last.missing == [watched.clone()]
        });

        fs::create_dir(&watched).unwrap();
        fs::write(watched.join("Momo.fb2"), "<FictionBook/>").unwrap();
        fs::write(watched.join("half.epub"), "PK").unwrap();
        round(&view, cx);
        round(&view, cx);
        wait(&view, cx, |view| titles(view) == ["Momo", "Emma"]);
        round(&view, cx);
        let last = view.read_with(cx, |view, _| view.keeper.last.unreadable.clone());
        assert_eq!(last, ["half.epub"]);
        assert!(view.read_with(cx, |view, _| view.message.is_none()));
    }

    #[gpui::test]
    fn backs_up_by_itself_and_restores_by_keyboard(cx: &mut TestAppContext) {
        let (folder, view, mut cx) = open(["Momo", "Dune"], cx);
        let cx = &mut cx;
        cx.advance_clock(SETTLED);
        let count = |view: &LibraryView| view.keeper.last.backups.len();
        wait(&view, cx, |view| count(view) == 1);
        round(&view, cx);
        assert_eq!(view.read_with(cx, |view, _| count(view)), 1, "once a day");

        cx.simulate_keystrokes("down");
        wait(&view, cx, |view| view.details.is_some());
        cx.simulate_keystrokes("delete");
        wait(&view, cx, |view| view.shown.len() == 1);
        cx.simulate_keystrokes(secondary!(","));
        // Behind the change of the folder and the four times.
        cx.simulate_keystrokes(&["tab"; 21].join(" "));
        cx.simulate_keystrokes("enter");
        wait(&view, cx, |view| view.shown.len() == 2);
        cx.advance_clock(Duration::ZERO);
        wait(&view, cx, |view| count(view) == 2);

        // A damaged one changes nothing, and says so.
        let newest = view.read_with(cx, |view, _| view.keeper.last.backups[0].clone());
        fs::write(&newest.path, "damaged").unwrap();
        view.update_in(cx, |view, window, cx| {
            view.restore(newest.path, window, cx);
        });
        let failed = |view: &LibraryView| match &view.message {
            Some(Message::Failed(text)) => text.contains(TEXTS.backup_damaged),
            _ => false,
        };
        wait(&view, cx, failed);
        let shown = |library: &Library| library.shelf(library::Order::Added).unwrap();
        let library = Folders::inside(folder.path()).open().unwrap();
        assert_eq!(shown(&library).books.len(), 2);
    }
}
