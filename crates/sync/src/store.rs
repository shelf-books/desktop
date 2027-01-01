// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use crate::{Error, connection::advance, now};
use anyhow::{Context, Result, ensure};
use iroh::SecretKey;
use rusqlite::{
    Connection, ErrorCode, OptionalExtension, Row, TransactionBehavior, params,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Map, Value};
use std::{
    collections::BTreeMap,
    path::Path,
    thread::sleep,
    time::{Duration, Instant},
};

const LATEST_FROM_NOW: i64 = 5 * 60 * 1000;
const LONGEST_WAIT: Duration = Duration::from_secs(5);

// A batch ends with the change that passes its limit, so both together have to fit into
// one message.
const CHANGE_LIMIT: usize = 4 << 20;
const BATCH_LIMIT: usize = 8 << 20;

/// The highest number known of each device.
pub type Have = BTreeMap<String, i64>;

#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct Change {
    pub item: String,
    #[serde(rename = "fields")]
    pub set: Map<String, Value>,
    /// Only for old data: when it was last edited, in milliseconds since 1970.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stamped {
    pub device: String,
    pub number: i64,
    pub time: (i64, i64),
    pub item: String,
    pub set: Map<String, Value>,
}

pub struct Store {
    connection: Connection,
    device: String,
    /// What `device` returned when this was opened.
    name: String,
}

impl Store {
    pub fn open(path: &Path, device: &str) -> Result<Store> {
        let mut connection = Connection::open(path)?;
        let start = Instant::now();

        // Two connections that turn WAL on can block each other. Waiting inside SQLite would
        // keep their locks, so each attempt gives up at once.
        connection.busy_timeout(Duration::ZERO)?;
        while let Err(error) = connection.execute_batch(include_str!("schema.sql")) {
            let is_busy = error.sqlite_error_code() == Some(ErrorCode::DatabaseBusy);
            ensure!(is_busy && start.elapsed() < LONGEST_WAIT, error);
            sleep(Duration::from_millis(10));
        }
        connection.busy_timeout(LONGEST_WAIT)?;

        // A transaction that reads before it writes fails if another one wrote meanwhile.
        connection.set_transaction_behavior(TransactionBehavior::Immediate);

        let mut store = Store {
            connection,
            device: device.into(),
            name: String::new(),
        };
        store.name = store.device()?;
        Ok(store)
    }

    /// The device that changes made here belong to. After `restore` it is a new one:
    /// otherwise this device would never ask others for its own lost changes.
    pub fn device(&self) -> Result<String> {
        let name = self
            .connection
            .prepare_cached(
                "SELECT name FROM renamed WHERE device = ?
                 ORDER BY number DESC LIMIT 1",
            )?
            .query_row([&self.device], |row| row.get(0))
            .optional()?;
        Ok(name.unwrap_or_else(|| self.device.clone()))
    }

    /// Writes everything as it is at one moment into a new file, also while other
    /// connections change it.
    pub fn back_up(&self, path: &Path) -> Result<()> {
        let path = path.to_str().context("path is not Unicode")?;
        self.connection.execute("VACUUM INTO ?", [path])?;
        Ok(())
    }

    /// Reads a file from `back_up` as a whole and fails if it is damaged.
    pub fn check(path: &Path) -> Result<()> {
        let connection = Connection::open(path)?;
        let state: String =
            connection.query_row("PRAGMA integrity_check(1)", [], |row| row.get(0))?;
        ensure!(state == "ok", state);
        // `open` would turn an empty file into an empty library.
        connection.prepare("SELECT 1 FROM fields, have")?;

        let store = Store::open(path, "")?;
        let mut have = Have::new();
        loop {
            let changes = store.missing(&have, u32::MAX)?;
            if changes.is_empty() {
                return Ok(());
            }
            advance(&mut have, &changes);
        }
    }

    /// Replaces everything by what is in a file from `back_up`, or changes nothing.
    pub fn restore(self, path: &Path) -> Result<()> {
        let path = path.to_str().context("path is not Unicode")?;
        self.connection.execute("ATTACH ? AS backup", [path])?;
        let transaction = self.connection.unchecked_transaction()?;
        transaction.execute_batch(
            "DELETE FROM main.fields;
             INSERT INTO main.fields (item, field, value, time, counter, device, number)
             SELECT item, field, value, time, counter, device, number FROM backup.fields;
             DELETE FROM main.have;
             INSERT INTO main.have SELECT device, highest FROM backup.have;",
        )?;
        let name = SecretKey::generate().public().to_string();
        transaction.execute(
            "INSERT INTO main.renamed (device, name) VALUES (?, ?)",
            [&self.device, &name],
        )?;
        Ok(transaction.commit()?)
    }

    /// Records changes made on this device, all or none.
    pub fn set(&self, changes: Vec<Change>) -> Result<()> {
        let transaction = self.connection.unchecked_transaction()?;
        let now = now();
        let time = self.next_time(now)?;
        let device = self.device()?;
        let mut number = self.have()?.get(&device).copied().unwrap_or(0);

        for change in changes {
            let known = self.item(&change.item)?;
            let mut set = change.set;
            set.retain(|field, value| known.get(field).unwrap_or(&Value::Null) != value);
            if set.is_empty() {
                continue;
            }

            number = now.max(number.saturating_add(1));
            self.record(&Stamped {
                device: device.clone(),
                number,
                time: change.time.map_or(time, |old| (old.min(now), 0)),
                item: change.item,
                set,
            })?;
        }
        Ok(transaction.commit()?)
    }

    /// The fields of an item, without cleared ones.
    pub fn item(&self, item: &str) -> Result<Map<String, Value>> {
        self.connection
            .prepare_cached(
                "SELECT json_group_object(field, json(value)) FROM fields
                 WHERE item = ? AND value <> 'null'",
            )?
            .query_one([item], |row| Ok(json(row, 0)))?
    }

    /// One field of all items that have it.
    pub fn field(&self, field: &str) -> Result<Vec<(String, Value)>> {
        self.connection
            .prepare_cached(
                "SELECT item, value FROM fields WHERE field = ? AND value <> 'null'",
            )?
            .query_and_then([field], |row| Ok((row.get(0)?, json(row, 1)?)))?
            .collect()
    }

    pub fn is_from_another_device(&self, item: &str, field: &str) -> Result<bool> {
        Ok(self
            .connection
            .prepare_cached(
                "SELECT 1 FROM fields WHERE item = ?1 AND field = ?2 AND device <> ?3
                 AND device NOT IN (SELECT name FROM renamed WHERE device = ?3)",
            )?
            .exists([item, field, &self.device])?)
    }

    /// Item, name and value of all fields whose name starts with the prefix.
    pub fn fields(&self, prefix: &str) -> Result<Vec<(String, String, Value)>> {
        self.connection
            .prepare_cached(
                "SELECT item, field, value FROM fields
                 WHERE field >= ?1 AND field < ?1 || char(0x10FFFF) AND value <> 'null'",
            )?
            .query_and_then([prefix], |row| {
                Ok((row.get(0)?, row.get(1)?, json(row, 2)?))
            })?
            .collect()
    }

    /// All items whose id starts with the prefix, also removed ones.
    pub fn items(&self, prefix: &str) -> Result<Vec<String>> {
        let items = self
            .connection
            .prepare_cached(
                "SELECT DISTINCT item FROM fields
                 WHERE item >= ?1 AND item < ?1 || char(0x10FFFF) AND value <> 'null'",
            )?
            .query_map([prefix], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        Ok(items)
    }

    /// Changes another device lacks. Those of each device are in the order of their
    /// numbers, so `have` stays true if only the first of them arrive. There can be more
    /// than those returned.
    pub fn missing(&self, have: &Have, limit: u32) -> Result<Vec<Stamped>> {
        let mut statement = self.connection.prepare_cached(
            "SELECT number, time, counter, item, json_group_object(field, json(value))
             FROM fields WHERE device = ? AND number > ?
             GROUP BY number, item ORDER BY number, item LIMIT ?",
        )?;
        let mut changes = Vec::new();
        let mut size = 0;

        for device in self.have()?.into_keys() {
            let known = have.get(&device).unwrap_or(&0);
            let rest = limit - changes.len() as u32;
            let rows = statement.query_and_then(
                params![device, known, rest],
                |row| -> Result<Stamped> {
                    Ok(Stamped {
                        device: device.clone(),
                        number: row.get(0)?,
                        time: (row.get(1)?, row.get(2)?),
                        item: row.get(3)?,
                        set: json(row, 4)?,
                    })
                },
            )?;
            for change in rows {
                let change = change?;
                size += serde_json::to_vec(&change)?.len();
                changes.push(change);
                if size > BATCH_LIMIT {
                    return Ok(changes);
                }
            }
        }
        Ok(changes)
    }

    /// Takes over changes from `missing` of another device, all or none.
    pub fn merge(&self, changes: &[Stamped]) -> Result<()> {
        let transaction = self.connection.unchecked_transaction()?;
        // They continue what was here before, so `have` would hide the gap between.
        ensure!(self.device()? == self.name, "a backup was restored");
        for change in changes {
            ensure!(change.time.0 <= now() + LATEST_FROM_NOW, Error::ClockOff);
            self.record(change)?;
        }
        Ok(transaction.commit()?)
    }

    pub fn have(&self) -> Result<Have> {
        let have = self
            .connection
            .prepare_cached("SELECT device, highest FROM have")?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<_, _>>()?;
        Ok(have)
    }

    /// Whether a book or cover of this library has this hash.
    pub(crate) fn has_file(&self, sha256: &str) -> Result<bool> {
        Ok(self
            .connection
            .prepare_cached(
                "SELECT 1 FROM fields WHERE field IN ('file', 'cover') AND value = ?",
            )?
            .exists([Value::from(sha256).to_string()])?)
    }

    fn next_time(&self, now: i64) -> Result<(i64, i64)> {
        let latest: Option<(i64, i64)> = self
            .connection
            .prepare_cached(
                "SELECT time, counter FROM fields WHERE time >= ?
                 ORDER BY time DESC, counter DESC LIMIT 1",
            )?
            .query_row([now], |row| Ok((row.get(0)?, row.get(1)?)))
            .optional()?;

        Ok(latest.map_or((now, 0), |(time, counter)| {
            (time, counter.saturating_add(1))
        }))
    }

    fn record(&self, change: &Stamped) -> Result<()> {
        let size = serde_json::to_vec(change)?.len();
        ensure!(size <= CHANGE_LIMIT, "change of {size} bytes is too large");
        let (time, counter) = change.time;

        // Pages from before pairing were counted on several devices: the highest wins.
        let mut statement = self.connection.prepare_cached(
            "INSERT INTO fields (item, field, value, time, counter, device, number)
             VALUES (?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT DO UPDATE SET
                 value = excluded.value, time = excluded.time, counter = excluded.counter,
                 device = excluded.device, number = excluded.number
             WHERE (
                 iif(item GLOB 'day:*:before' AND field = 'pages',
                     excluded.value - value, 0),
                 excluded.time, excluded.counter, excluded.device, excluded.number
             ) > (0, time, counter, device, number)",
        )?;
        for (field, value) in &change.set {
            let value = value.to_string();
            statement.execute(params![
                change.item,
                field,
                value,
                time,
                counter,
                change.device,
                change.number
            ])?;
        }

        self.connection
            .prepare_cached(
                "INSERT INTO have VALUES (?, ?) ON CONFLICT DO UPDATE
                 SET highest = max(highest, excluded.highest)",
            )?
            .execute(params![change.device, change.number])?;
        Ok(())
    }
}

fn json<T: DeserializeOwned>(row: &Row, column: usize) -> Result<T> {
    Ok(serde_json::from_str(row.get_ref(column)?.as_str()?)?)
}
