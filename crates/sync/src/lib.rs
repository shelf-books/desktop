// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Map, Value};
use std::{collections::BTreeMap, path::Path, time::SystemTime};

/// The highest number known of each device.
pub type Have = BTreeMap<String, i64>;

pub struct Change {
    pub item: String,
    pub set: Map<String, Value>,
    /// Only for old data: when it was last edited, in milliseconds since 1970.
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
}

impl Store {
    pub fn open(path: &Path, device: &str) -> Result<Store> {
        let mut connection = Connection::open(path)?;
        connection.execute_batch(include_str!("schema.sql"))?;

        // A transaction that reads before it writes fails if another one wrote meanwhile.
        connection.set_transaction_behavior(TransactionBehavior::Immediate);

        let device = device.to_owned();
        Ok(Store { connection, device })
    }

    /// Records changes made on this device, all or none.
    pub fn set(&self, changes: Vec<Change>) -> Result<()> {
        let transaction = self.connection.unchecked_transaction()?;
        let now = SystemTime::UNIX_EPOCH.elapsed()?.as_millis() as i64;
        let time = self.next_time(now)?;
        let mut number = self.have()?.get(&self.device).copied().unwrap_or(0);

        for change in changes {
            let known = self.item(&change.item)?;
            let mut set = change.set;
            set.retain(|field, value| known.get(field).unwrap_or(&Value::Null) != value);
            if set.is_empty() {
                continue;
            }

            number = now.max(number.saturating_add(1));
            self.record(&Stamped {
                device: self.device.clone(),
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
    /// numbers, so `have` stays true if only the first of them arrive.
    pub fn missing(&self, have: &Have, limit: u32) -> Result<Vec<Stamped>> {
        let mut statement = self.connection.prepare_cached(
            "SELECT number, time, counter, item, json_group_object(field, json(value))
             FROM fields WHERE device = ? AND number > ?
             GROUP BY number, item ORDER BY number, item LIMIT ?",
        )?;
        let mut changes = Vec::new();

        for device in self.have()?.into_keys() {
            let known = have.get(&device).unwrap_or(&0);
            let rest = limit - changes.len() as u32;
            let rows = statement.query_and_then(params![device, known, rest], |row| {
                Ok(Stamped {
                    device: device.clone(),
                    number: row.get(0)?,
                    time: (row.get(1)?, row.get(2)?),
                    item: row.get(3)?,
                    set: json(row, 4)?,
                })
            })?;
            changes.extend(rows.collect::<Result<Vec<_>>>()?);
        }
        Ok(changes)
    }

    /// Takes over changes from `missing` of another device, all or none.
    pub fn merge(&self, changes: &[Stamped]) -> Result<()> {
        let transaction = self.connection.unchecked_transaction()?;
        for change in changes {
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
