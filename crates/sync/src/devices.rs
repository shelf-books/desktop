// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use crate::{Library, now};
use anyhow::{Context, Result};
use iroh::SecretKey;
use rusqlite::{Connection, OptionalExtension, Params, params};
use std::{
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
};

/// The key of this device, the devices paired with it and what they share.
pub struct Devices(Mutex<Connection>);

impl Devices {
    pub fn open(path: &Path) -> Result<Devices> {
        let connection = Connection::open(path)?;
        connection.execute_batch(include_str!("devices.sql"))?;

        #[cfg(unix)]
        {
            use std::{fs, os::unix::fs::PermissionsExt};
            fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
        }
        connection.execute(
            "INSERT INTO key SELECT ? WHERE NOT EXISTS (SELECT 1 FROM key)",
            [SecretKey::generate().to_bytes()],
        )?;
        Ok(Devices(Mutex::new(connection)))
    }

    pub fn key(&self) -> Result<SecretKey> {
        let secret: [u8; 32] =
            self.database()
                .query_row("SELECT secret FROM key", [], |row| row.get(0))?;
        Ok(SecretKey::from_bytes(&secret))
    }

    pub fn add(
        &self,
        id: &str,
        name: &str,
        libraries: &[Library],
        received: bool,
    ) -> Result<()> {
        let mut database = self.database();
        let transaction = database.transaction()?;
        transaction.execute(
            "INSERT INTO devices VALUES (?1, ?2, ?3)
             ON CONFLICT DO UPDATE SET name = ?2, seen = ?3",
            params![id, name, now()],
        )?;
        for library in libraries {
            // Otherwise a device that may only read could offer the library back to get
            // more rights.
            transaction.execute(
                "INSERT INTO shared VALUES (?, ?, ?, ?) ON CONFLICT DO UPDATE
                 SET access = excluded.access WHERE received = excluded.received",
                params![id, library.id, format!("{:?}", library.right), received],
            )?;
        }
        Ok(transaction.commit()?)
    }

    pub fn remove(&self, id: &str) -> Result<()> {
        let mut database = self.database();
        let transaction = database.transaction()?;
        transaction.execute("DELETE FROM shared WHERE device = ?", [id])?;
        transaction.execute("DELETE FROM devices WHERE id = ?", [id])?;
        Ok(transaction.commit()?)
    }

    /// Id, name and when it was last connected.
    pub fn list(&self) -> Result<Vec<(String, String, i64)>> {
        let database = self.database();
        let mut statement = database.prepare("SELECT * FROM devices ORDER BY name")?;
        let devices = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
            .collect::<Result<_, _>>()?;
        Ok(devices)
    }

    pub fn saw(&self, id: &str) -> Result<()> {
        self.database().execute(
            "UPDATE devices SET seen = ? WHERE id = ?",
            params![now(), id],
        )?;
        Ok(())
    }

    pub fn is_paired(&self, id: &str) -> Result<bool> {
        self.any("SELECT 1 FROM devices WHERE id = ?", [id])
    }

    pub fn may_see(&self, device: &str, library: &str) -> Result<bool> {
        self.any(
            "SELECT 1 FROM shared WHERE device = ? AND library = ?",
            [device, library],
        )
    }

    /// The libraries shared with a device.
    pub fn libraries(&self, device: &str) -> Result<Vec<String>> {
        self.strings("SELECT library FROM shared WHERE device = ?", device)
    }

    /// The libraries whose changes are taken from a device.
    pub fn sources(&self, device: &str) -> Result<Vec<String>> {
        self.strings(
            "SELECT library FROM shared
             WHERE device = ? AND (received OR access <> 'Read')",
            device,
        )
    }

    /// The devices that must not change a library.
    pub fn readers(&self, library: &str) -> Result<Vec<String>> {
        self.strings(
            "SELECT device FROM shared
             WHERE library = ? AND NOT received AND access = 'Read'",
            library,
        )
    }

    pub fn is_read_only(&self, library: &str) -> Result<bool> {
        let rights = self.strings(
            "SELECT access FROM shared WHERE library = ? AND received",
            library,
        )?;
        Ok(!rights.is_empty() && rights.iter().all(|right| right == "Read"))
    }

    pub fn add_file(&self, sha256: &str, path: &Path) -> Result<()> {
        let path = path.to_str().context("path is not Unicode")?;
        self.database()
            .execute("INSERT OR REPLACE INTO files VALUES (?, ?)", [sha256, path])?;
        Ok(())
    }

    pub fn file(&self, sha256: &str) -> Result<Option<PathBuf>> {
        let path: Option<String> = self
            .database()
            .query_row("SELECT path FROM files WHERE sha256 = ?", [sha256], |row| {
                row.get(0)
            })
            .optional()?;
        Ok(path.map(PathBuf::from))
    }

    fn any(&self, sql: &str, parameters: impl Params) -> Result<bool> {
        Ok(self.database().prepare_cached(sql)?.exists(parameters)?)
    }

    fn strings(&self, sql: &str, parameter: &str) -> Result<Vec<String>> {
        let database = self.database();
        let mut statement = database.prepare_cached(sql)?;
        let strings = statement
            .query_map([parameter], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        Ok(strings)
    }

    fn database(&self) -> MutexGuard<'_, Connection> {
        self.0
            .lock()
            .expect("no thread panics while it uses the database")
    }
}
