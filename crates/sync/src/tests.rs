// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use crate::{
    Change, Error, Have, Library, Right, Sync,
    connection::{Request, address, bind, receive_message, send_message},
    pairing::temporary_key,
};
use anyhow::Result;
use iroh::{EndpointId, SecretKey};
use serde_json::{Value, json};
use std::{
    fs,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use tempfile::TempDir;

const LIBRARY: &str = "a1";

fn device(name: &str) -> (Sync, TempDir) {
    let folder = tempfile::tempdir().unwrap();
    let device = Sync::open(folder.path(), name).unwrap();
    device.start().unwrap();
    (device, folder)
}

fn id(device: &Sync) -> String {
    device.inner.key.public().to_string()
}

fn library(right: Right) -> Vec<Library> {
    vec![Library {
        id: LIBRARY.into(),
        name: "Home".into(),
        right,
    }]
}

/// Offers a code, uses it on the other side and returns both results.
fn meet<T>(
    computer: &Sync,
    libraries: Vec<Library>,
    use_code: impl FnOnce(&str) -> T,
) -> (Result<()>, T) {
    let (sender, receiver) = mpsc::channel();
    thread::scope(|scope| {
        let show = move |code: &str| sender.send(code.to_owned()).unwrap();
        let offer = scope.spawn(|| computer.offer(show, |_| libraries));
        let used = use_code(&receiver.recv().unwrap());
        (offer.join().unwrap(), used)
    })
}

fn pair(computer: &Sync, phone: &Sync, right: Right) {
    let (offered, paired) = meet(computer, library(right), |code| phone.pair(code));
    offered.unwrap();
    assert_eq!(paired.unwrap().1, library(right));
}

fn set(device: &Sync, field: &str, value: Value) -> Result<()> {
    let set = [(field.to_owned(), value)].into_iter().collect();
    device.set(
        LIBRARY,
        vec![Change {
            item: "work:1".into(),
            set,
            time: None,
        }],
    )
}

fn get(device: &Sync, field: &str) -> Value {
    let item = device.inner.store(LIBRARY).unwrap().item("work:1").unwrap();
    item.get(field).cloned().unwrap_or_default()
}

fn until(what: &str, is_true: impl Fn() -> bool) {
    let start = Instant::now();
    while !is_true() {
        assert!(start.elapsed() < Duration::from_secs(120), "never: {what}");
        thread::sleep(Duration::from_millis(50));
    }
}

fn error<T: std::fmt::Debug>(result: Result<T>) -> Error {
    result.unwrap_err().downcast().unwrap()
}

/// Asks like a program that ignores all rules of this crate.
fn ask(key: SecretKey, target: &Sync, request: &Request) -> Result<Value> {
    target.runtime.block_on(async {
        let endpoint = bind(key, b"none", false).await?;
        let target: EndpointId = target.inner.key.public();
        let connection = endpoint.connect(address(target), b"shelf/sync/1").await?;
        let (mut send, mut receive) = connection.open_bi().await?;
        send_message(&mut send, request).await?;

        let answer = receive_message(&mut receive, 1 << 20);
        tokio::time::timeout(Duration::from_secs(5), answer).await?
    })
}

fn all_changes() -> Request {
    Request::Changes {
        library: LIBRARY.into(),
        have: Have::new(),
    }
}

#[test]
fn a_code_pairs_one_device_once() {
    let (computer, _folder) = device("Computer");
    let (phone, _folder) = device("Phone\n");
    let (late, _folder) = device("Late");

    let (offered, code) = meet(&computer, library(Right::Work), |code| {
        let typed = format!("https://app.shlf.bid/pair#{}", code.to_lowercase());
        let (name, libraries) = phone.pair(&typed).unwrap();
        assert_eq!(
            (name.as_str(), libraries),
            ("Computer", library(Right::Work))
        );
        code.to_owned()
    });
    offered.unwrap();
    assert_eq!(error(late.pair(&code)), Error::WrongCode);

    let devices = computer.devices().unwrap();
    assert_eq!(devices.len(), 1);
    assert_eq!(
        (&devices[0].id, devices[0].name.as_str()),
        (&id(&phone), "Phone")
    );
}

#[test]
fn wrong_codes_and_refused_devices_get_nothing() {
    let (computer, _folder) = device("Computer");
    let (phone, _folder) = device("Phone");
    assert_eq!(error(phone.pair("K7QM-2XRD")), Error::WrongCode);

    let (offered, refused) = meet(&computer, Vec::new(), |code| {
        assert_eq!(error(phone.pair("K7QM-2XRD-9HTA")), Error::WrongCode);
        phone.pair(code)
    });
    assert_eq!(error(offered), Error::Refused);
    assert_eq!(error(refused), Error::Refused);
    assert!(computer.devices().unwrap().is_empty());
    assert!(phone.devices().unwrap().is_empty());
}

#[test]
fn the_temporary_key_is_not_enough_to_pair() {
    let (computer, _folder) = device("Computer");
    let (offered, ()) = meet(&computer, library(Right::Work), |code| {
        computer.runtime.block_on(async {
            let target = temporary_key(&code.replace('-', "")).public();
            let endpoint = bind(SecretKey::generate(), b"none", false).await.unwrap();
            for _ in 0..10 {
                let connecting = endpoint.connect(address(target), b"shelf/pair/1");
                let connection = connecting.await.unwrap();
                let (mut send, mut receive) = connection.open_bi().await.unwrap();
                let hello = json!({ "id": endpoint.id(), "name": "Phone" });
                send_message(&mut send, &hello).await.unwrap();
                assert!(receive_message::<Value>(&mut receive, 1000).await.is_err());
            }
        });
    });
    assert_eq!(error(offered), Error::WrongCode);
    assert!(computer.devices().unwrap().is_empty());
}

#[test]
fn stop_ends_what_waits() {
    let (computer, _folder) = device("Computer");
    let (offered, ()) = meet(&computer, library(Right::Work), |_| computer.stop());
    assert_eq!(error(offered), Error::Cancelled);
}

#[test]
fn an_offer_ends_alone_and_pairs_nobody_afterwards() {
    let (computer, _folder) = device("Computer");
    let (phone, _folder) = device("Phone");
    let (offered, ()) =
        meet(&computer, library(Right::Work), |_| computer.cancel_offer());
    assert_eq!(error(offered), Error::Cancelled);

    let (sender, receiver) = mpsc::channel();
    let show = move |code: &str| sender.send(code.to_owned()).unwrap();
    let choose = |_: &str| {
        computer.cancel_offer();
        library(Right::Work)
    };
    thread::scope(|scope| {
        let offer = scope.spawn(|| computer.offer(show, choose));
        assert_eq!(error(phone.pair(&receiver.recv().unwrap())), Error::Refused);
        assert_eq!(error(offer.join().unwrap()), Error::Cancelled);
    });
    assert!(computer.devices().unwrap().is_empty());

    pair(&computer, &phone, Right::Work);
}

#[test]
fn other_devices_sync_while_the_user_thinks() {
    let (computer, _folder) = device("Computer");
    let (phone, _folder) = device("Phone");
    let (guest, _folder) = device("Guest");
    pair(&computer, &phone, Right::Work);

    let (sender, receiver) = mpsc::channel();
    let show = move |code: &str| sender.send(code.to_owned()).unwrap();
    let choose = |_: &str| {
        set(&computer, "title", json!("Momo")).unwrap();
        until("a change while choosing", || get(&phone, "title") == "Momo");
        library(Right::Read)
    };
    thread::scope(|scope| {
        let offer = scope.spawn(|| computer.offer(show, choose));
        let (_, libraries) = guest.pair(&receiver.recv().unwrap()).unwrap();
        assert_eq!(libraries, library(Right::Read));
        offer.join().unwrap().unwrap();
    });
}

#[test]
fn changes_the_app_stores_itself_arrive_live() {
    let (computer, _folder) = device("Computer");
    let (phone, _folder) = device("Phone");
    pair(&computer, &phone, Right::Work);
    set(&computer, "title", json!("Momo")).unwrap();
    until("first changes", || get(&phone, "title") == "Momo");

    let set = [("rating".to_owned(), json!(4))].into_iter().collect();
    let item = "work:1".into();
    let changes = vec![Change {
        item,
        set,
        time: None,
    }];
    computer.inner.store(LIBRARY).unwrap().set(changes).unwrap();
    computer.library_changed();
    until("a change of the app", || get(&phone, "rating") == 4);
}

#[test]
fn changes_arrive_live_and_after_a_break() {
    let (computer, _folder) = device("Computer");
    let (phone, _folder) = device("Phone");
    set(&computer, "title", json!("Momo")).unwrap();
    pair(&computer, &phone, Right::Work);
    until("first changes", || get(&phone, "title") == "Momo");

    let after = phone
        .changes(LIBRARY, Have::new(), Duration::ZERO)
        .unwrap()
        .1;
    set(&computer, "rating", json!(4)).unwrap();
    let (changes, after) = phone
        .changes(LIBRARY, after, Duration::from_secs(20))
        .unwrap();
    assert_eq!(changes[0].set["rating"], 4);
    assert!(
        phone
            .changes(LIBRARY, after, Duration::ZERO)
            .unwrap()
            .0
            .is_empty()
    );

    set(&phone, "rating", json!(5)).unwrap();
    until("a change of the phone", || get(&computer, "rating") == 5);

    phone.stop();
    until("the break", || !computer.devices().unwrap()[0].connected);
    set(&phone, "notes", json!("On the train")).unwrap();
    set(&computer, "pages", json!(304)).unwrap();
    phone.start().unwrap();
    until("catching up", || {
        get(&computer, "notes") == "On the train" && get(&phone, "pages") == 304
    });
}

#[test]
fn a_file_continues_after_an_interruption() {
    let (computer, _folder) = device("Computer");
    let (phone, folder) = device("Phone");
    pair(&computer, &phone, Right::Read);
    until("connection", || phone.devices().unwrap()[0].connected);

    let [book, target, part] =
        ["book.epub", "copy.epub", "copy.epub.part"].map(|name| folder.path().join(name));
    let content: Vec<u8> = (0..60_000_000u32).map(|byte| (byte / 7) as u8).collect();
    fs::write(&book, &content).unwrap();
    let sha256 = computer.share_file(&book).unwrap();
    assert_eq!(error(phone.fetch_file(&sha256, &target)), Error::NotFound);
    set(&computer, "file", json!(sha256)).unwrap();

    thread::scope(|scope| {
        let fetch = scope.spawn(|| phone.fetch_file(&sha256, &target));
        until("progress", || {
            phone
                .progress(&sha256)
                .is_some_and(|progress| progress.done > 0)
        });
        phone.cancel(&sha256);
        assert_eq!(error(fetch.join().unwrap()), Error::Cancelled);
    });
    let arrived = fs::metadata(&part).unwrap().len();
    assert!(0 < arrived && arrived < content.len() as u64);
    assert!(!target.exists());

    phone.fetch_file(&sha256, &target).unwrap();
    assert!(fs::read(&target).unwrap() == content);

    fs::write(&part, "something else").unwrap();
    assert_eq!(error(phone.fetch_file(&sha256, &target)), Error::NotFound);
    assert!(!part.exists());
}

#[test]
fn the_app_is_asked_only_for_files_a_device_may_have() {
    let (computer, folder) = device("Computer");
    let (phone, _folder) = device("Phone");
    pair(&computer, &phone, Right::Read);
    until("connection", || phone.devices().unwrap()[0].connected);

    let [shared, moved, target] =
        ["shared.epub", "moved.epub", "copy.epub"].map(|name| folder.path().join(name));
    fs::write(&shared, "Momo").unwrap();
    let sha256 = computer.share_file(&shared).unwrap();
    fs::rename(&shared, &moved).unwrap();

    let (sender, asked) = mpsc::channel();
    computer.find_files_with(move |sha256| {
        sender.send(sha256.to_owned()).unwrap();
        Some(moved.clone())
    });
    assert_eq!(error(phone.fetch_file(&sha256, &target)), Error::NotFound);
    assert!(asked.try_recv().is_err());

    set(&computer, "file", json!(sha256)).unwrap();
    phone.fetch_file(&sha256, &target).unwrap();
    assert_eq!(asked.try_recv().unwrap(), sha256);
    assert_eq!(fs::read(&target).unwrap(), b"Momo");
}

#[test]
fn unknown_and_removed_devices_get_nothing() {
    let (computer, _folder) = device("Computer");
    let (phone, _folder) = device("Phone");
    pair(&computer, &phone, Right::Manage);
    set(&computer, "title", json!("Momo")).unwrap();
    until("first changes", || get(&phone, "title") == "Momo");

    assert!(ask(SecretKey::generate(), &computer, &all_changes()).is_err());
    let other = Request::Changes {
        library: "b2".into(),
        have: Have::new(),
    };
    phone.stop();
    let key = phone.inner.key.clone();
    assert!(ask(key.clone(), &computer, &other).is_err());
    assert!(ask(key.clone(), &computer, &all_changes()).is_ok());

    phone.start().unwrap();
    until("connection", || phone.devices().unwrap()[0].connected);
    computer.remove(&id(&phone)).unwrap();
    set(&computer, "title", json!("The Grey Gentlemen")).unwrap();
    set(&phone, "rating", json!(1)).unwrap();
    thread::sleep(Duration::from_secs(3));
    assert_eq!(get(&phone, "title"), "Momo");
    assert_eq!(get(&computer, "rating"), Value::Null);

    phone.stop();
    assert!(ask(key, &computer, &all_changes()).is_err());
}

#[test]
fn a_device_that_may_only_read_changes_nothing() {
    let (computer, _folder) = device("Computer");
    let (second, _folder) = device("Second computer");
    let (phone, _folder) = device("Phone");
    pair(&computer, &phone, Right::Read);
    pair(&computer, &second, Right::Work);
    assert_eq!(error(set(&phone, "rating", json!(1))), Error::ReadOnly);

    // As a changed app would do, also through another device.
    let changes = || {
        let set = [("rating".to_owned(), json!(1))].into_iter().collect();
        vec![Change {
            item: "work:1".into(),
            set,
            time: None,
        }]
    };
    phone.inner.store(LIBRARY).unwrap().set(changes()).unwrap();
    let stolen = phone
        .inner
        .store(LIBRARY)
        .unwrap()
        .missing(&Have::new(), 9)
        .unwrap();
    second.inner.store(LIBRARY).unwrap().merge(&stolen).unwrap();
    phone.library_changed();
    set(&second, "title", json!("Momo")).unwrap();

    until("other changes", || get(&computer, "title") == "Momo");
    assert_eq!(get(&computer, "rating"), Value::Null);

    // Offering the library back gives the phone no more rights.
    pair(&phone, &computer, Right::Manage);
    assert!(
        !computer
            .inner
            .devices
            .sources(&id(&phone))
            .unwrap()
            .contains(&LIBRARY.into())
    );
}

#[test]
fn apps_can_use_json() {
    let (computer, _folder) = device("Computer");
    let call = |request: Value| -> Value {
        serde_json::from_str(&computer.call(&request.to_string())).unwrap()
    };
    let changes = json!([{ "item": "work:1", "fields": { "rating": 5 }, "time": 7 }]);
    let set = json!({ "call": "set", "library": LIBRARY, "changes": changes });
    assert_eq!(call(set), json!({ "ok": null }));
    assert_eq!(get(&computer, "rating"), 5);

    assert_eq!(call(json!({ "call": "devices" })), json!({ "ok": [] }));
    let pair = json!({ "call": "pair", "code": "no" });
    assert_eq!(call(pair), json!({ "error": "wrong_code" }));
    let unsafe_id = json!({ "call": "set", "library": "../x", "changes": [] });
    assert_eq!(call(unsafe_id), json!({ "error": "storage" }));
}

#[test]
fn a_restored_library_gets_the_newer_changes_again() {
    let (computer, folder) = device("Computer");
    let (phone, _folder) = device("Phone");
    pair(&computer, &phone, Right::Work);
    set(&computer, "rating", json!(1)).unwrap();
    let copy = folder.path().join("copy");
    computer
        .inner
        .store(LIBRARY)
        .unwrap()
        .back_up(&copy)
        .unwrap();
    set(&computer, "rating", json!(2)).unwrap();
    set(&phone, "notes", json!("later")).unwrap();
    until("the phone has it", || get(&phone, "rating") == 2);
    until("the computer has it", || get(&computer, "notes") == "later");
    let wait = Duration::from_millis(10);
    let (_, after) = computer.changes(LIBRARY, Have::new(), wait).unwrap();

    // Without a break in the connection.
    let store = computer.inner.store(LIBRARY).unwrap();
    store.restore(&copy).unwrap();
    assert_eq!(get(&computer, "rating"), 1);
    assert_eq!(get(&computer, "notes"), Value::Null);
    computer.library_changed();

    until("its own change is back", || get(&computer, "rating") == 2);
    until("the other one is back", || {
        get(&computer, "notes") == "later"
    });
    let (changes, _) = computer.changes(LIBRARY, after, wait).unwrap();
    assert!(!changes.is_empty(), "the window hears of them");
    set(&computer, "review", json!("new")).unwrap();
    until("the phone hears more", || get(&phone, "review") == "new");
}
