// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

//! Pairing with other devices, and staying the same as them while the app runs.

use crate::{
    details::time_text,
    field::{Field, FieldEvent},
    folders::Folders,
    library_view::{Librarian, LibraryView},
    reader::Reader,
    settings::{DEVICES_ROW, link, note, row, section, text_button},
    texts::TEXTS,
    theme::Theme,
};
use anyhow::{Context as _, Error, Result, ensure};
use futures::{
    channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded},
    executor::block_on,
};
use gpui::{
    Bounds, Context, Div, Entity, FontWeight, Role, SharedString, Stateful, Task, Window,
    black, canvas, div, fill, point, prelude::*, px, size, white,
};
use qrcode::QrCode;
use std::{
    collections::HashSet,
    fs,
    path::Path,
    sync::{Arc, Mutex, MutexGuard, OnceLock, mpsc},
    thread,
    time::Duration,
};
use sync::{Have, Right, Sync};

/// How often the state of the devices is looked at.
const WAIT: Duration = Duration::from_secs(2);
/// Between two changes that are shown, so thousands do not hold up the window.
const PAUSE: Duration = Duration::from_millis(500);
const RETRY: Duration = Duration::from_secs(60);
/// What the last changes get to reach the other devices when the window closes.
const LAST_CHANGES: Duration = Duration::from_millis(300);
const CLOSING: Duration = Duration::from_millis(1500);

const MODULE: f32 = 6.0;
/// Phones need this many empty modules around the code.
const QUIET: usize = 4;

/// What the page shows about other devices.
pub struct Devices {
    pub link: Link,
    pub has_started: bool,
    /// None until they are read.
    paired: Option<Vec<Paired>>,
    pairing: Option<Pairing>,
    /// Why nothing was paired.
    problem: Option<SharedString>,
    /// Of another computer.
    code: Entity<Field>,
}

impl Devices {
    pub fn new(
        link: Link,
        window: &mut Window,
        cx: &mut Context<LibraryView>,
    ) -> Devices {
        let code = cx.new(|cx| {
            let (label, hint) = (TEXTS.other_code, "XXXX-XXXX-XXXX");
            Field::new(label, hint, Role::TextInput, window, cx)
        });
        cx.subscribe_in(&code, window, |view, code, event, window, cx| {
            // It is also done when the focus leaves it.
            let is_used = code.read(cx).focus.is_focused(window);
            if is_used && matches!(event, FieldEvent::Done) {
                view.join_computer(window, cx);
            }
        })
        .detach();
        Devices {
            link,
            has_started: false,
            paired: None,
            pairing: None,
            problem: None,
            code,
        }
    }

    pub fn has_others(&self) -> bool {
        self.paired
            .as_ref()
            .is_some_and(|paired| !paired.is_empty())
    }
}

#[derive(Clone, PartialEq)]
struct Paired {
    id: String,
    name: String,
    is_connected: bool,
    state: String,
}

/// Dropping it refuses the device that waits for an answer.
struct Pairing {
    /// None while the code is made.
    code: Option<String>,
    guest: Option<(String, mpsc::Sender<bool>)>,
    /// Whether it uses the code of another computer.
    is_joining: bool,
    _events: Task<()>,
}

enum Event {
    Paired(Vec<Paired>),
    Changed,
    /// The cover or file of this book.
    Arrived(String),
    /// This computer has another library now.
    Joined,
    Failed(Error),
}

enum Offer {
    Code(String),
    /// The name of a device, and where the answer goes.
    Guest(String, mpsc::Sender<bool>),
    Ended(Result<()>),
}

/// The connection to other devices, which all threads share. Empty until it is open.
/// Its threads keep it until the app ends, so the window never waits for its end.
#[derive(Clone, Default)]
pub struct Link(Arc<OnceLock<Open>>);

struct Open {
    sync: Sync,
    folders: Folders,
    /// The id. It changes when this computer joins another one.
    library: Mutex<String>,
    events: UnboundedSender<Event>,
    /// Held while this computer pairs, so it does so only once.
    offering: Mutex<()>,
    has_paired: mpsc::Sender<()>,
    /// Wakes the threads that fetch covers and books.
    fetchers: [mpsc::Sender<()>; 2],
}

impl Link {
    fn open(&self, folders: Folders) -> UnboundedReceiver<Event> {
        let (events, received) = unbounded();
        let link = self.clone();
        thread::spawn(move || {
            if let Err(error) = link.run(folders, &events) {
                events.unbounded_send(Event::Failed(error)).ok();
            }
        });
        received
    }

    fn run(&self, folders: Folders, events: &UnboundedSender<Event>) -> Result<()> {
        let library = folders.open()?;
        let mut followed = (library.id().to_owned(), library.store.have()?);
        let sync = Sync::open(&folders.data, &computer_name())?;
        let own = folders.clone();
        sync.find_files_with(move |hash| own.open().ok()?.find_file(hash).ok()?);

        let (has_paired, paired) = mpsc::channel();
        let (covers, cover_needed) = mpsc::channel();
        let (books, book_needed) = mpsc::channel();
        let open = self.0.get_or_init(|| Open {
            sync,
            folders,
            library: Mutex::new(library.id().into()),
            events: events.clone(),
            offering: Mutex::default(),
            has_paired,
            fetchers: [covers, books],
        });
        drop(library);

        // Two threads, so a large book does not hold up the covers.
        let link = self.clone();
        thread::spawn(move || {
            link.fetch_when_needed(&cover_needed, Open::fetch_covers);
        });
        let link = self.clone();
        thread::spawn(move || {
            let mut unreadable = HashSet::new();
            link.fetch_when_needed(&book_needed, |open| {
                open.fetch_books(&mut unreadable)
            });
        });

        let mut known = None;
        loop {
            match open.follow(&mut known, &mut followed, &paired) {
                Err(error) if is(&error, sync::Error::Cancelled) => return Ok(()),
                Err(error) => {
                    open.tell(Event::Failed(error));
                    thread::sleep(RETRY);
                }
                Ok(()) => {}
            }
        }
    }

    fn fetch_when_needed(
        &self,
        needed: &mpsc::Receiver<()>,
        mut fetch: impl FnMut(&Open) -> Result<()>,
    ) {
        let Some(open) = self.0.get() else {
            return;
        };
        let mut is_cut_off = false;
        loop {
            match is_cut_off {
                true => drop(needed.recv_timeout(RETRY)),
                false => drop(needed.recv()),
            }
            while needed.try_recv().is_ok() {}

            let result = if open.is_connected() {
                fetch(open)
            } else {
                Err(sync::Error::Offline.into())
            };
            is_cut_off = matches!(&result, Err(error) if is(error, sync::Error::Offline));
            if let Err(error) = result
                && !error.is::<sync::Error>()
            {
                open.tell(Event::Failed(error));
            }
        }
    }

    /// Tells the other devices that this one has changes for them.
    pub fn library_changed(&self) {
        if let Some(open) = self.0.get() {
            open.sync.library_changed();
        }
    }

    /// Says goodbye to the devices that are there. Returns soon, even if the network does
    /// not answer, and at once if there is nobody to tell.
    pub fn close(&self) {
        let (sender, closed) = mpsc::channel::<()>();
        let link = self.clone();
        thread::spawn(move || {
            let Some(open) = link.0.get() else {
                return drop(sender);
            };
            let is_offering = open.offering.try_lock().is_err();
            if open.is_connected() {
                thread::sleep(LAST_CHANGES);
            } else if !is_offering {
                return drop(sender);
            }
            open.sync.stop();
            drop(sender);
        });
        closed.recv_timeout(CLOSING).ok();
    }

    /// Works on another thread than the one of the window.
    fn spawn(&self, work: impl FnOnce(&Open) + Send + 'static) {
        let link = self.clone();
        thread::spawn(move || link.0.get().map(work));
    }
}

impl Open {
    fn tell(&self, event: Event) {
        self.events.unbounded_send(event).ok();
    }

    fn is_connected(&self) -> bool {
        let devices = self.sync.devices().unwrap_or_default();
        devices.iter().any(|device| device.connected)
    }

    /// Reports the devices if they are not as `known`, then waits for their changes.
    fn follow(
        &self,
        known: &mut Option<Vec<Paired>>,
        (followed, have): &mut (String, Have),
        has_paired: &mpsc::Receiver<()>,
    ) -> Result<()> {
        let devices = self.paired()?;
        if devices.is_empty() {
            self.tell(Event::Paired(Vec::new()));
            *known = None;
            return self.wait_for_pairing(has_paired);
        }
        let is_new = |device: &Paired| {
            let known = known.as_ref().is_some_and(|known| known.contains(device));
            device.is_connected && !known
        };
        let has_connected = devices.iter().any(is_new);
        if known.as_ref() != Some(&devices) {
            *known = Some(devices.clone());
            self.tell(Event::Paired(devices));
        }

        self.sync.start()?;
        let library = lock(&self.library).clone();
        if library != *followed {
            (*followed, *have) = (library, Have::new());
        }
        let mut has_changed = false;
        let mut wait = WAIT;
        loop {
            let (changes, next) = self.sync.changes(followed, have.clone(), wait)?;
            *have = next;
            if changes.is_empty() {
                break;
            }
            (has_changed, wait) = (true, Duration::ZERO);
        }
        if has_connected || has_changed {
            for fetcher in &self.fetchers {
                fetcher.send(())?;
            }
        }
        if has_changed {
            self.tell(Event::Changed);
            thread::sleep(PAUSE);
        }
        Ok(())
    }

    /// Whoever pairs nothing contacts nobody.
    fn wait_for_pairing(&self, has_paired: &mpsc::Receiver<()>) -> Result<()> {
        // `stop` would end a code that is shown.
        let offering = lock(&self.offering);
        if self.sync.devices()?.is_empty() {
            self.sync.stop();
            drop(offering);
            has_paired.recv()?;
        }
        Ok(())
    }

    fn paired(&self) -> Result<Vec<Paired>> {
        let devices = self.sync.devices()?.into_iter().map(|device| Paired {
            state: match device.connected {
                _ if device.clock_off => TEXTS.clock_off.into(),
                true => TEXTS.connected.into(),
                false => format!("{}: {}", TEXTS.last_connected, time_text(device.seen)),
            },
            id: device.id,
            name: device.name,
            is_connected: device.connected,
        });
        Ok(devices.collect())
    }

    fn offer(&self, events: &UnboundedSender<Offer>) -> Result<()> {
        let _offering = lock(&self.offering);
        let show = |code: &str| {
            let is_wanted = events.unbounded_send(Offer::Code(code.into())).is_ok();
            // It was cancelled before there was something to cancel.
            if !is_wanted {
                self.sync.cancel_offer();
            }
        };
        let choose = |name: &str| {
            let (sender, answer) = mpsc::channel();
            events
                .unbounded_send(Offer::Guest(name.into(), sender))
                .ok();
            let library = sync::Library {
                id: lock(&self.library).clone(),
                name: "Shelf".into(),
                right: Right::Work,
            };
            // Without an answer if the window cancelled.
            let is_allowed = answer.recv().unwrap_or(false);
            is_allowed.then_some(library).into_iter().collect()
        };
        self.sync.offer(show, choose)?;
        self.tell_paired()
    }

    fn tell_paired(&self) -> Result<()> {
        self.tell(Event::Paired(self.paired()?));
        self.has_paired.send(())?;
        Ok(())
    }

    /// Pairs by the code of another computer. Its library becomes the one of this
    /// computer too, with the books of both.
    fn join(
        &self,
        code: &str,
        librarian: &Librarian,
        events: &UnboundedSender<Offer>,
    ) -> Result<()> {
        let _offering = lock(&self.offering);
        // It was cancelled before there was something to cancel.
        ensure!(!events.is_closed(), sync::Error::Cancelled);
        let (_, libraries) = self.sync.pair(code)?;
        if let Err(error) = self.move_to(libraries, librarian) {
            for device in self.sync.devices()? {
                self.sync.remove(&device.id)?;
            }
            return Err(error);
        }
        self.tell(Event::Joined);
        self.tell_paired()
    }

    fn move_to(
        &self,
        libraries: Vec<sync::Library>,
        librarian: &Librarian,
    ) -> Result<()> {
        let shared = libraries.into_iter().next().context(TEXTS.refused)?;
        let (id, folders) = (shared.id.clone(), self.folders.clone());
        // On the thread of the library, so no change of the user is lost.
        block_on(librarian.ask(move |library| {
            if library.id() != id {
                *library = folders.join(&id, library)?;
            }
            Ok(())
        }))?;
        *lock(&self.library) = shared.id;
        Ok(())
    }

    fn fetch_covers(&self) -> Result<()> {
        let library = self.folders.open()?;
        let folder = library.picture_folder();
        fs::create_dir_all(folder)?;
        for (book, hash) in library.missing_pictures()? {
            if self.fetch(&hash, &folder.join(&hash))? {
                self.tell(Event::Arrived(book));
            }
        }
        Ok(())
    }

    fn fetch_books(&self, unreadable: &mut HashSet<String>) -> Result<()> {
        let folder = self.folders.cache.join("arriving");
        fs::create_dir_all(&folder)?;
        for (book, hash) in self.folders.open()?.missing_files()? {
            let path = folder.join(&hash);
            if unreadable.contains(&hash) || !self.fetch(&hash, &path)? {
                continue;
            }
            // Opened again, because the folder of the books can be another one by now.
            match self.folders.open()?.receive(&book, &path) {
                Ok(_) => self.tell(Event::Arrived(book)),
                // The file stays, so it is not fetched again and again.
                Err(_) => drop(unreadable.insert(hash)),
            }
        }
        Ok(())
    }

    /// Returns false if no connected device has the file.
    fn fetch(&self, hash: &str, path: &Path) -> Result<bool> {
        if path.exists() {
            return Ok(true);
        }
        match self.sync.fetch_file(hash, path) {
            Err(error) if is(&error, sync::Error::NotFound) => Ok(false),
            result => result.map(|()| true),
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .expect("no thread panics while it holds a lock")
}

fn is(error: &Error, word: sync::Error) -> bool {
    error.downcast_ref() == Some(&word)
}

/// Other devices show this name.
fn computer_name() -> String {
    let name = gethostname::gethostname().to_string_lossy().into_owned();
    let name = name.split('.').next().unwrap_or_default();
    if name.is_empty() { "Shelf" } else { name }.into()
}

impl LibraryView {
    /// Opens the connection once the library is visible, so the start stays as fast.
    pub fn open_devices(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut events = self.devices.link.open(self.folders.clone());
        cx.spawn_in(window, async move |view, cx| {
            while let Ok(event) = events.recv().await {
                view.update_in(cx, |view, window, cx| {
                    view.device_event(event, window, cx);
                })
                .ok();
            }
        })
        .detach();
    }

    fn device_event(
        &mut self,
        event: Event,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            Event::Paired(paired) => self.devices.paired = Some(paired),
            Event::Changed => self.show_changes(window, cx),
            Event::Arrived(book) => self.load_covers_again(&book, window, cx),
            Event::Joined => {
                // It still has the library from before.
                self.settings.syncer = None;
                self.forget_missing_covers();
                self.open_covers(window, cx);
                self.show_changes(window, cx);
            }
            Event::Failed(error) => self.fail(&error, cx),
        }
        cx.notify();
    }

    /// Shows what was changed in the library, also in an open book.
    pub fn show_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reload(window, cx);
        if let Some(reader) = &self.reader {
            reader.update(cx, Reader::load_marks);
        }
    }

    fn pair_device(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.start_pairing(false, Open::offer, window, cx);
    }

    fn join_computer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let code = self.devices.code.read(cx).text().to_owned();
        if code.trim().is_empty() || self.devices.pairing.is_some() {
            return;
        }
        let librarian = self.librarian.clone();
        let join = move |open: &Open, events: &_| open.join(&code, &librarian, events);
        self.start_pairing(true, join, window, cx);
        // The field that had it is gone.
        window.focus(&self.settings.focus, cx);
    }

    fn start_pairing(
        &mut self,
        is_joining: bool,
        pair: impl FnOnce(&Open, &UnboundedSender<Offer>) -> Result<()> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (sender, mut events) = unbounded();
        self.devices.link.spawn(move |open| {
            let result = pair(open, &sender);
            sender.unbounded_send(Offer::Ended(result)).ok();
        });
        let events = cx.spawn_in(window, async move |view, cx| {
            while let Ok(event) = events.recv().await {
                view.update(cx, |view, cx| view.offer_event(event, cx)).ok();
            }
        });
        self.devices.problem = None;
        self.devices.pairing = Some(Pairing {
            code: None,
            guest: None,
            is_joining,
            _events: events,
        });
        cx.notify();
    }

    fn offer_event(&mut self, event: Offer, cx: &mut Context<Self>) {
        let Some(pairing) = &mut self.devices.pairing else {
            return;
        };
        match event {
            Offer::Code(code) => pairing.code = Some(code),
            Offer::Guest(name, answer) => pairing.guest = Some((name, answer)),
            Offer::Ended(result) => {
                let is_joining = pairing.is_joining;
                self.devices.pairing = None;
                if result.is_ok() {
                    self.devices.code.update(cx, Field::clear);
                }
                let problem = result.err().map(|error| match error.downcast_ref() {
                    Some(sync::Error::WrongCode) if is_joining => TEXTS.wrong_code.into(),
                    Some(sync::Error::Refused) if is_joining => TEXTS.refused.into(),
                    Some(sync::Error::WrongCode) => TEXTS.code_ended.into(),
                    Some(sync::Error::Offline) => TEXTS.device_gone.into(),
                    _ => format!("{}: {error:#}", TEXTS.failed).into(),
                });
                self.devices.problem = problem;
            }
        }
        self.settings.shows_sources = false;
        self.settings.scroll.scroll_to_item(DEVICES_ROW);
        cx.notify();
    }

    fn allow_guest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pairing = self.devices.pairing.as_mut();
        let guest = pairing.and_then(|pairing| {
            pairing.code = None;
            pairing.guest.take()
        });
        if let Some((_, answer)) = guest {
            answer.send(true).ok();
        }
        // The button that had it is gone.
        window.focus(&self.settings.focus, cx);
        cx.notify();
    }

    /// Also refuses the device that asks. Returns false if there was nothing to cancel.
    pub fn cancel_pairing(&mut self, cx: &mut Context<Self>) -> bool {
        self.devices.problem = None;
        let Some(pairing) = self.devices.pairing.take() else {
            return false;
        };
        cx.notify();
        match self.devices.link.0.get() {
            // Nothing else is connected, because only a computer without devices joins.
            Some(open) if pairing.is_joining => open.sync.stop(),
            Some(open) => open.sync.cancel_offer(),
            None => {}
        }
        true
    }

    fn remove_device(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.settings.focus, cx);
        self.devices.link.spawn(move |open| {
            let removed = open.sync.remove(&id).and_then(|()| open.paired());
            open.tell(removed.map_or_else(Event::Failed, Event::Paired));
        });
    }

    pub fn devices_section(&self, theme: Theme, cx: &Context<Self>) -> Stateful<Div> {
        let devices = &self.devices;
        let paired = devices.paired.iter().flatten().map(|device| {
            let id = device.id.clone();
            let remove = text_button(theme, id.clone(), TEXTS.remove)
                .aria_label(format!("{}: {}", TEXTS.remove, device.name))
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.remove_device(id.clone(), window, cx);
                }));
            let state = note(theme, device.state.clone());
            row(device.name.clone()).child(state).child(remove)
        });
        let pairing = match &devices.pairing {
            Some(pairing) => Some(pairing.render(theme, cx)),
            None => devices.paired.as_ref().map(|_| {
                let pair = text_button(theme, "pair", TEXTS.pair);
                let pair = pair.on_click(cx.listener(|view, _, window, cx| {
                    view.pair_device(window, cx);
                }));
                div().flex().ml(px(-10.0)).child(pair)
            }),
        };
        let problem = devices.problem.clone();
        let count = devices.paired.as_ref().map(Vec::len);
        let join = match count.filter(|_| devices.pairing.is_none()) {
            Some(0) => Some(self.join_form(theme, cx)),
            Some(_) => Some(div().child(note(theme, TEXTS.join_from_there))),
            None => None,
        };
        let iroh = link(theme, "https://www.iroh.computer");
        section(theme, icon!("monitor-smartphone"), TEXTS.devices)
            .children(paired)
            .children(problem.map(|it| note(theme, it).role(Role::Alert)))
            .children(pairing)
            .children(join.map(|it| it.pb_2()))
            .child(note(theme, TEXTS.devices_note))
            .child(div().flex().ml(px(-10.0)).child(iroh))
    }

    fn join_form(&self, theme: Theme, cx: &Context<Self>) -> Div {
        let join = text_button(theme, "join", TEXTS.join);
        let join = join.on_click(cx.listener(|view, _, window, cx| {
            view.join_computer(window, cx);
        }));
        let code = div().w(px(200.0)).rounded_md().bg(theme.page);
        let code = code.child(self.devices.code.clone());
        let form = div().flex().items_center().gap_2().py_2();
        div()
            .child(note(theme, TEXTS.join_help))
            .child(form.child(code).child(join))
    }
}

impl Pairing {
    fn render(&self, theme: Theme, cx: &Context<LibraryView>) -> Div {
        // The same place and id as the button before, so it keeps the focus.
        let label = match self.guest {
            Some(_) => TEXTS.refuse,
            None => TEXTS.cancel,
        };
        let cancel =
            text_button(theme, "pair", label).on_click(cx.listener(|view, _, _, cx| {
                view.cancel_pairing(cx);
            }));
        let buttons = div().flex().gap_2().ml(px(-10.0)).pb_2().child(cancel);

        if let Some((name, _)) = &self.guest {
            let allow = theme.main_button("allow", TEXTS.allow);
            let allow = allow.on_click(cx.listener(|view, _, window, cx| {
                view.allow_guest(window, cx);
            }));
            let question = format!("{name} {}", TEXTS.wants_library);
            let question = note(theme, question).role(Role::Alert);
            let question = question.text_color(theme.text).py_2();
            return div().child(question).child(buttons.child(allow));
        }

        if self.is_joining {
            let help = note(theme, TEXTS.joining).text_color(theme.text);
            return div().child(help.role(Role::Status).py_2()).child(buttons);
        }

        let code = self.code.as_ref().map(|code| {
            let text = div()
                .id("code")
                .role(Role::Paragraph)
                .aria_label(code.clone())
                .py_2()
                .text_xl()
                .font_weight(FontWeight::SEMIBOLD)
                .child(code.clone());
            let help = div()
                .flex_1()
                .min_w_0()
                .child(note(theme, TEXTS.pair_help).text_color(theme.text))
                .child(text)
                .child(note(theme, TEXTS.pair_limit));
            let picture = qr_code(&pairing_address(code));
            div().flex().gap_6().py_2().children(picture).child(help)
        });
        div().children(code).child(buttons)
    }
}

/// What follows `#` never reaches a server.
fn pairing_address(code: &str) -> String {
    format!("https://app.shlf.bid/pair#{}", code.replace('-', ""))
}

/// Dark on light in all colours of the window, because phones expect that.
fn qr_code(address: &str) -> Option<Stateful<Div>> {
    let code = QrCode::new(address).ok()?;
    let (width, modules) = (code.width(), code.to_colors());
    let side = px(MODULE * (width + 2 * QUIET) as f32);
    let paint = move |area: Bounds<_>, (), window: &mut Window, _: &mut _| {
        for (index, module) in modules.iter().enumerate() {
            if *module == qrcode::Color::Light {
                continue;
            }
            let place = |index: usize| px(MODULE * (index + QUIET) as f32);
            let corner = point(place(index % width), place(index / width));
            let module = Bounds::new(area.origin + corner, size(px(MODULE), px(MODULE)));
            window.paint_quad(fill(module, black()));
        }
    };
    let picture = canvas(|_, _, _| (), paint).size_full();
    Some(
        div()
            .id("qr code")
            .role(Role::Image)
            .aria_label(TEXTS.qr_code)
            .size(side)
            .flex_none()
            .rounded_md()
            .bg(white())
            .child(picture),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library_view::{
        Message,
        tests::{open, wait},
    };
    use gpui::{Entity, TestAppContext, VisualTestContext};
    use library::{Change, Library};
    use serde_json::{Value, json};
    use std::{thread::JoinHandle, time::Instant};
    use tempfile::TempDir;

    type Answer = JoinHandle<Result<(String, Vec<sync::Library>)>>;

    struct Phone {
        sync: Arc<Sync>,
        folder: TempDir,
        have: Mutex<Have>,
    }

    impl Phone {
        fn new() -> Phone {
            let folder = tempfile::tempdir().unwrap();
            let sync = Sync::open(folder.path(), "Pixel").unwrap();
            sync.start().unwrap();
            let (sync, have) = (Arc::new(sync), Mutex::default());
            Phone { sync, folder, have }
        }

        /// Uses the code of the window until the user is asked.
        fn ask(&self, view: &Entity<LibraryView>, cx: &mut VisualTestContext) -> Answer {
            let code = |view: &LibraryView| view.devices.pairing.as_ref()?.code.clone();
            wait(view, cx, |view| code(view).is_some());
            let code = view.read_with(cx, |view, _| code(view).unwrap());
            let sync = self.sync.clone();
            let answer = thread::spawn(move || sync.pair(&pairing_address(&code)));
            wait(view, cx, |view| guest(view) == Some("Pixel"));
            answer
        }

        fn set(&self, view: &Entity<LibraryView>, item: &str, set: Value, cx: &Cx) {
            let set = set.as_object().unwrap().clone();
            let (item, time) = (item.into(), None);
            let library = library(view, cx).id().to_owned();
            self.sync
                .set(&library, vec![Change { item, set, time }])
                .unwrap();
        }

        fn share(&self, name: &str, content: &[u8]) -> String {
            let path = self.folder.path().join(name);
            fs::write(&path, content).unwrap();
            self.sync.share_file(&path).unwrap()
        }

        /// Waits until this field of a book arrives.
        fn hears(&self, library: &str, field: &str, value: &Value) {
            let start = Instant::now();
            let mut have = self.have.lock().unwrap();
            loop {
                assert!(start.elapsed() < Duration::from_secs(120), "never: {field}");
                let wait = Duration::from_secs(1);
                let (changes, next) =
                    self.sync.changes(library, have.clone(), wait).unwrap();
                *have = next;
                if changes.iter().any(|it| it.set.get(field) == Some(value)) {
                    return;
                }
            }
        }
    }

    type Cx = VisualTestContext;

    fn library(view: &Entity<LibraryView>, cx: &Cx) -> Library {
        view.read_with(cx, |view, _| view.folders.open().unwrap())
    }

    fn guest(view: &LibraryView) -> Option<&str> {
        let guest = view.devices.pairing.as_ref()?.guest.as_ref();
        guest.map(|(name, _)| name.as_str())
    }

    fn count(view: &LibraryView) -> Option<usize> {
        view.devices.paired.as_ref().map(Vec::len)
    }

    fn error<T: std::fmt::Debug>(result: Result<T>) -> sync::Error {
        result.unwrap_err().downcast().unwrap()
    }

    /// A window that is paired with a phone, all by keyboard.
    fn paired<'a>(
        titles: impl IntoIterator<Item = &'a str>,
        cx: &mut TestAppContext,
    ) -> (TempDir, Entity<LibraryView>, Cx, Phone) {
        let (folder, view, mut cx) = open(titles, cx);
        let phone = Phone::new();
        wait(&view, &mut cx, |view| count(view) == Some(0));
        cx.simulate_keystrokes(secondary!(","));
        // Behind the side bar, the tabs and all other sections with buttons.
        cx.simulate_keystrokes(&["tab"; 23].join(" "));
        cx.simulate_keystrokes("enter");
        let answer = phone.ask(&view, &mut cx);
        cx.simulate_keystrokes("tab enter");
        wait(&view, &mut cx, |view| {
            count(view) == Some(1) && view.devices.pairing.is_none()
        });
        assert_eq!(answer.join().unwrap().unwrap().1[0].right, Right::Work);
        cx.simulate_keystrokes("escape");
        (folder, view, cx, phone)
    }

    #[gpui::test]
    fn exchanges_changes_covers_and_books_with_a_phone(cx: &mut TestAppContext) {
        cx.update(crate::reader::bind_keys);
        let (_folder, view, mut cx, phone) = paired(["Momo"], cx);
        let cx = &mut cx;
        let id = library(&view, cx).id().to_owned();
        phone.hears(&id, "title", &json!("Momo"));

        let mut picture = std::io::Cursor::new(Vec::new());
        let blue = image::RgbImage::from_pixel(20, 30, image::Rgb([0, 0, 255]));
        blue.write_to(&mut picture, image::ImageFormat::Png)
            .unwrap();
        let cover = phone.share("cover", picture.get_ref());
        let file = phone.share("Emma.txt", b"Emma Woodhouse, handsome, clever, and rich");
        let emma = json!({ "title": "Emma", "added": 9, "file": file, "cover": cover });
        phone.set(&view, "book:7", emma, cx);
        wait(&view, cx, |view| view.shown.len() == 2);
        wait(&view, cx, |view| {
            let mut pictures = view.pictures.iter();
            pictures.any(|((_, book), picture)| {
                book == "book:7" && matches!(picture, crate::books::Picture::Ready(_))
            })
        });
        let find = library(&view, cx);
        wait(&view, cx, |_| find.file("book:7").unwrap().is_some());

        cx.simulate_keystrokes(secondary!("f"));
        cx.simulate_keystrokes("down");
        wait(&view, cx, |view| view.details.is_some());
        cx.simulate_keystrokes("enter");
        wait(&view, cx, |view| view.reader.is_some());
        cx.simulate_keystrokes("escape");
        wait(&view, cx, |view| view.reader.is_none());
        cx.simulate_keystrokes("delete");
        phone.hears(&id, "removed", &json!(true));

        cx.simulate_keystrokes(secondary!(","));
        cx.simulate_keystrokes(&["tab"; 23].join(" "));
        cx.simulate_keystrokes("enter");
        wait(&view, cx, |view| count(view) == Some(0));
        phone.set(&view, "book:8", json!({ "title": "Persuasion" }), cx);
        thread::sleep(2 * WAIT);
        cx.run_until_parked();
        assert!(view.read_with(cx, |view, _| view.shown.len() == 1));
        assert!(library(&view, cx).store.item("book:8").unwrap().is_empty());
    }

    /// Another computer with one book, which shows a code and gives this answer.
    fn other_computer(is_allowed: bool) -> (Phone, String, JoinHandle<Result<()>>) {
        let other = Phone::new();
        // It once had a book that the window has.
        let books = [
            ("book:7", json!({ "title": "Emma" })),
            ("book:0", json!({ "title": "Momo", "removed": true })),
        ];
        let books = books.map(|(item, set)| Change {
            item: item.into(),
            set: set.as_object().unwrap().clone(),
            time: None,
        });
        other.sync.set(OTHER, books.into()).unwrap();
        let (sender, code) = mpsc::channel();
        let sync = other.sync.clone();
        let library = sync::Library {
            id: OTHER.into(),
            name: "Shelf".into(),
            right: Right::Work,
        };
        let offer = thread::spawn(move || {
            let show = |code: &str| sender.send(code.to_owned()).unwrap();
            sync.offer(show, |_| {
                is_allowed.then_some(library).into_iter().collect()
            })
        });
        (other, code.recv().unwrap(), offer)
    }

    const OTHER: &str = "0f";

    #[gpui::test]
    fn joins_another_computer_by_its_code(cx: &mut TestAppContext) {
        let (_folder, view, mut cx) = open(["Momo"], cx);
        let cx = &mut cx;
        wait(&view, cx, |view| count(view) == Some(0));
        let (other, code, offer) = other_computer(true);
        cx.simulate_keystrokes(secondary!(","));
        cx.simulate_keystrokes(&["tab"; 24].join(" "));
        cx.simulate_input(&code.to_lowercase());
        cx.simulate_keystrokes("enter");

        wait(&view, cx, |view| {
            count(view) == Some(1) && view.devices.pairing.is_none()
        });
        offer.join().unwrap().unwrap();
        wait(&view, cx, |view| view.shown.len() == 2);
        assert_eq!(library(&view, cx).id(), OTHER);
        other.hears(OTHER, "author", &json!("Ende"));

        // Later changes go both ways too.
        cx.simulate_keystrokes("escape down");
        wait(&view, cx, |view| view.details.is_some());
        cx.simulate_keystrokes("delete");
        other.hears(OTHER, "removed", &json!(true));
        let dune = json!({ "title": "Dune" }).as_object().unwrap().clone();
        let (item, time) = ("book:8".into(), None);
        let dune = vec![Change {
            item,
            set: dune,
            time,
        }];
        other.sync.set(OTHER, dune).unwrap();
        wait(&view, cx, |view| view.shown.len() == 2);
    }

    #[gpui::test]
    fn keeps_its_library_if_it_joins_nobody(cx: &mut TestAppContext) {
        let (_folder, view, mut cx) = open(["Momo"], cx);
        let cx = &mut cx;
        wait(&view, cx, |view| count(view) == Some(0));
        let id = library(&view, cx).id().to_owned();
        let join = |code: &str, cx: &mut Cx| {
            let field = view.read_with(cx, |view, _| view.devices.code.clone());
            field.update(cx, |field, cx| {
                field.clear(cx);
                field.type_text(code, cx);
            });
            view.update_in(cx, LibraryView::join_computer);
        };
        let problem = |view: &LibraryView| view.devices.problem.clone();

        join("wrong", cx);
        wait(&view, cx, |view| {
            problem(view) == Some(TEXTS.wrong_code.into())
        });
        let (_other, code, offer) = other_computer(false);
        join(&code, cx);
        wait(&view, cx, |view| {
            problem(view) == Some(TEXTS.refused.into())
        });
        assert_eq!(error(offer.join().unwrap()), sync::Error::Refused);

        // Cancelled while the other computer is looked for.
        join("K7QM-2XRD-9HTA", cx);
        assert!(view.update(cx, |view, cx| view.cancel_pairing(cx)));
        let (_other, code, offer) = other_computer(true);
        assert_eq!(library(&view, cx).id(), id);
        join(&code, cx);
        wait(&view, cx, |view| count(view) == Some(1));
        offer.join().unwrap().unwrap();
    }

    #[gpui::test]
    fn refuses_and_cancels(cx: &mut TestAppContext) {
        let (_folder, view, mut cx) = open(["Momo"], cx);
        let cx = &mut cx;
        let phone = Phone::new();
        wait(&view, cx, |view| count(view) == Some(0));

        view.update_in(cx, LibraryView::pair_device);
        let answer = phone.ask(&view, cx);
        cx.simulate_keystrokes("escape");
        assert_eq!(error(answer.join().unwrap()), sync::Error::Refused);

        // Before there is a code. The next one is valid nevertheless.
        view.update_in(cx, |view, window, cx| {
            view.pair_device(window, cx);
            assert!(view.cancel_pairing(cx));
            view.pair_device(window, cx);
        });
        let answer = phone.ask(&view, cx);
        assert!(view.read_with(cx, |view, _| view.devices.problem.is_none()));

        // The phone gives up before the user answers.
        phone.sync.stop();
        assert!(answer.join().unwrap().is_err());
        view.update_in(cx, LibraryView::allow_guest);
        wait(&view, cx, |view| view.devices.problem.is_some());
        assert_eq!(view.read_with(cx, |view, _| count(view)), Some(0));
        let has_failed =
            |view: &LibraryView| matches!(view.message, Some(Message::Failed(_)));
        assert!(!view.read_with(cx, |view, _| has_failed(view)));
    }

    #[gpui::test]
    fn sends_the_last_change_and_closes_while_a_phone_waits(cx: &mut TestAppContext) {
        let (_folder, view, mut cx, phone) = paired(["Momo", "Emma"], cx);
        let cx = &mut cx;
        let id = library(&view, cx).id().to_owned();
        phone.hears(&id, "title", &json!("Momo"));
        view.update_in(cx, LibraryView::pair_device);
        let other = Phone::new();
        let answer = other.ask(&view, cx);
        cx.simulate_keystrokes("down");
        wait(&view, cx, |view| view.details.is_some());
        cx.simulate_keystrokes("delete");

        let start = Instant::now();
        assert!(cx.simulate_close());
        assert!(start.elapsed() < 2 * CLOSING);

        phone.hears(&id, "removed", &json!(true));
        assert_eq!(error(answer.join().unwrap()), sync::Error::Refused);
    }
}
