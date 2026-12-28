// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use anyhow::Result;
use fastrand::Rng;
use serde_json::{Map, Value, json};
use std::{fs, path::Path, thread, time::SystemTime};
use sync::{Change, Error, Have, Stamped, Store};

fn store(device: &str) -> Store {
    Store::open(Path::new(":memory:"), device).unwrap()
}

fn fields(fields: Value) -> Map<String, Value> {
    serde_json::from_value(fields).unwrap()
}

fn set(store: &Store, item: &str, set: Value, time: Option<i64>) {
    let (item, set) = (item.to_owned(), fields(set));
    store.set(vec![Change { item, set, time }]).unwrap();
}

fn pull(to: &Store, from: &Store, limit: u32) -> usize {
    let changes = from.missing(&to.have().unwrap(), limit).unwrap();
    to.merge(&changes).unwrap();
    changes.len()
}

fn everything(store: &Store) -> Vec<Stamped> {
    store.missing(&Have::new(), u32::MAX).unwrap()
}

fn random_change(random: &mut Rng) -> Change {
    let item = random.choice(["work:1", "work:2", "day:2026-12-27:before"]);
    let field = random.choice(["pages", "rating", "list:Summer"]).unwrap();
    let other = random.choice(["notes", "position", "added"]).unwrap();
    let (small, fraction) = (random.u8(..9), random.f64());
    let value = random.choice([json!(small), json!(fraction), json!(null)]);

    Change {
        item: item.unwrap().to_owned(),
        set: fields(json!({ field: value, other: random.u8(..9) })),
        time: random.bool().then(|| random.i64(0..3)),
    }
}

#[test]
fn stores_end_the_same_in_any_order() {
    for seed in 0..100 {
        let mut random = Rng::with_seed(seed);
        let stores = ["a", "b", "c", "d"].map(store);

        for _ in 0..100 {
            let [to, from] = [random.usize(..4), random.usize(..4)];
            if random.bool() {
                stores[to].set(vec![random_change(&mut random)]).unwrap();
            } else {
                pull(&stores[to], &stores[from], random.u32(1..5));
            }
        }

        // Only neighbours meet, so the others need changes to be passed on.
        while (1..4).any(|right| {
            let [left, right] = [&stores[right - 1], &stores[right]];
            pull(left, right, 3) + pull(right, left, 3) > 0
        }) {}

        for other in &stores[1..] {
            assert_eq!(everything(&stores[0]), everything(other), "seed {seed}");
        }
    }
}

#[test]
fn replaced_changes_leave_no_gap() {
    let [a, b, c] = ["a", "b", "c"].map(store);
    set(&a, "work:1", json!({ "title": "Momo" }), None);
    set(&a, "work:1", json!({ "rating": 3 }), None);
    pull(&b, &a, 9);
    set(&b, "work:1", json!({ "rating": 5 }), None);

    assert_eq!(pull(&c, &b, 1), 1);
    assert_eq!(
        c.item("work:1").unwrap(),
        fields(json!({ "title": "Momo" }))
    );

    pull(&c, &a, 9);
    assert_eq!(c.item("work:1").unwrap()["rating"], 3);

    pull(&c, &b, 9);
    assert_eq!(c.item("work:1").unwrap()["rating"], 5);
    assert_eq!(c.have().unwrap(), b.have().unwrap());
    assert_eq!(pull(&c, &b, 9), 0);
}

#[test]
fn an_answer_is_later_than_what_it_answers() {
    let [a, b] = ["a", "b"].map(store);
    let now = SystemTime::UNIX_EPOCH.elapsed().unwrap().as_millis() as i64;
    let soon = now + 60_000;
    let future = Stamped {
        device: "z".into(),
        number: 1,
        time: (soon, 7),
        item: "work:1".into(),
        set: fields(json!({ "rating": 1 })),
    };
    let too_far = Stamped {
        time: (i64::MAX, 0),
        ..future.clone()
    };
    assert!(a.merge(&[too_far]).unwrap_err().is::<Error>());
    a.merge(&[future]).unwrap();
    set(&a, "work:1", json!({ "rating": 2 }), None);
    pull(&b, &a, 9);

    assert_eq!(b.item("work:1").unwrap()["rating"], 2);
    assert_eq!(everything(&b)[0].time, (soon, 8));
}

#[test]
fn the_higher_device_wins_at_equal_times() {
    let [a, b] = ["a", "b"].map(store);
    set(&a, "work:1", json!({ "title": "From a" }), Some(5));
    set(&b, "work:1", json!({ "title": "From b" }), Some(5));
    pull(&a, &b, 9);
    pull(&b, &a, 9);

    assert_eq!(a.item("work:1").unwrap()["title"], "From b");
    assert_eq!(b.item("work:1").unwrap()["title"], "From b");
}

#[test]
fn old_data_only_fills_gaps_and_is_never_from_the_future() {
    let a = store("a");
    set(&a, "work:1", json!({ "rating": 5 }), None);
    set(
        &a,
        "work:1",
        json!({ "rating": 1, "notes": "Old" }),
        Some(0),
    );
    set(&a, "work:2", json!({ "rating": 1 }), Some(i64::MAX));
    assert!(everything(&a).iter().all(|change| change.time.0 < i64::MAX));
    set(&a, "work:2", json!({ "rating": 2 }), None);

    let expected = json!({ "rating": 5, "notes": "Old" });
    assert_eq!(a.item("work:1").unwrap(), fields(expected));
    assert_eq!(a.item("work:2").unwrap()["rating"], 2);
}

#[test]
fn the_highest_number_of_pages_from_before_wins() {
    let [a, b] = ["a", "b"].map(store);
    for (store, pages) in [(&a, 100), (&b, 20)] {
        set(
            store,
            "day:2026-12-27:before",
            json!({ "pages": pages }),
            None,
        );
        set(store, "day:2026-12-27:b", json!({ "pages": pages }), None);
    }
    pull(&a, &b, 9);
    pull(&b, &a, 9);

    for store in [a, b] {
        assert_eq!(store.item("day:2026-12-27:before").unwrap()["pages"], 100);
        assert_eq!(store.item("day:2026-12-27:b").unwrap()["pages"], 20);
    }
}

#[test]
fn null_clears_and_equal_values_are_not_recorded() {
    let a = store("a");
    set(
        &a,
        "work:1",
        json!({ "rating": 5, "later version": [1] }),
        None,
    );
    set(&a, "work:10", json!({ "rating": 4 }), None);
    let before = a.have().unwrap();
    set(&a, "work:1", json!({ "rating": 5, "notes": null }), None);
    assert_eq!(a.have().unwrap(), before);

    set(&a, "work:1", json!({ "rating": null }), None);
    assert_eq!(
        a.item("work:1").unwrap(),
        fields(json!({ "later version": [1] }))
    );
    assert_eq!(a.field("rating").unwrap(), [("work:10".into(), json!(4))]);

    set(&a, "work:10", json!({ "rating": null }), None);
    assert_eq!(a.items("work:").unwrap(), ["work:1"]);
    let changes = everything(&a);
    let cleared = |change: &Stamped| change.set.get("rating") == Some(&json!(null));
    assert!(
        changes
            .iter()
            .all(|change| cleared(change) || change.item == "work:1")
    );
}

#[test]
fn numbers_grow_after_a_restart_even_if_the_last_one_was_replaced() -> Result<()> {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("restart");
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path)?;
    let file = path.join("library.db");
    let last = i64::MAX / 2;

    let replaced = |device: &str, number, time| Stamped {
        device: device.into(),
        number,
        time: (time, 0),
        item: "work:1".into(),
        set: fields(json!({ "rating": time })),
    };
    let first = Store::open(&file, "a")?;
    first.merge(&[replaced("a", last, 1), replaced("b", 1, 2)])?;
    drop(first);

    let again = Store::open(&file, "a")?;
    set(&again, "work:1", json!({ "rating": 3 }), None);
    assert_eq!(again.have()?["a"], last + 1);
    Ok(())
}

#[test]
fn several_connections_of_a_device_write_at_once() {
    for _ in 0..20 {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("library.db");
        thread::scope(|scope| {
            for writer in 0..6 {
                let file = &file;
                scope.spawn(move || {
                    for count in 0..10 {
                        let store = Store::open(file, "a").unwrap();
                        let item = format!("work:{writer}-{count}");
                        set(&store, &item, json!({ "rating": 1 }), None);
                    }
                });
            }
        });

        let changes = everything(&Store::open(&file, "a").unwrap());
        assert_eq!(changes.len(), 60);
        let is_later = |pair: &[Stamped]| {
            pair[0].number < pair[1].number && pair[0].time < pair[1].time
        };
        assert!(changes.windows(2).all(is_later));
    }
}

#[test]
fn restores_as_a_new_device() {
    let folder = tempfile::tempdir().unwrap();
    let [path, copy] = ["library", "copy"].map(|name| folder.path().join(name));
    let own = Store::open(&path, "a").unwrap();
    set(&own, "work:1", json!({ "rating": 1 }), None);
    own.back_up(&copy).unwrap();
    set(&own, "work:1", json!({ "rating": 2 }), None);
    let other = store("b");
    pull(&other, &own, 9);

    Store::check(&copy).unwrap();
    Store::open(&path, "a").unwrap().restore(&copy).unwrap();
    // It was open meanwhile, so it must not hide what is missing now.
    let late = other.missing(&Have::new(), 9).unwrap();
    assert!(own.merge(&late).is_err());

    let own = Store::open(&path, "a").unwrap();
    assert_ne!(own.device().unwrap(), "a");
    assert_eq!(own.item("work:1").unwrap()["rating"], 1);
    set(&own, "work:1", json!({ "notes": "n" }), None);
    pull(&other, &own, 9);
    pull(&own, &other, 9);
    assert_eq!(own.item("work:1").unwrap()["rating"], 2);
    assert_eq!(everything(&own), everything(&other));
}
