// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

mod connection;
mod devices;
mod files;
mod pairing;
mod store;
#[cfg(test)]
mod tests;

use anyhow::{Result, bail, ensure};
use connection::{Session, advance};
use devices::Devices;
use files::{Find, Transfer};
use iroh::SecretKey;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime},
};
pub use store::{Change, Have, Stamped, Store};
use tokio::{runtime::Runtime, sync::watch, time::timeout};
use tokio_util::sync::CancellationToken;

/// What the apps translate. Every other error is "storage".
#[derive(Clone, Copy, Debug, PartialEq, thiserror::Error)]
pub enum Error {
    #[error("wrong_code")]
    WrongCode,
    #[error("refused")]
    Refused,
    #[error("offline")]
    Offline,
    #[error("clock_off")]
    ClockOff,
    #[error("read_only")]
    ReadOnly,
    #[error("cancelled")]
    Cancelled,
    #[error("not_found")]
    NotFound,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Right {
    Read,
    Work,
    Manage,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Library {
    pub id: String,
    pub name: String,
    pub right: Right,
}

#[derive(Debug, Serialize)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub connected: bool,
    /// When it was last connected, in milliseconds since 1970.
    pub seen: i64,
    pub clock_off: bool,
}

/// The name of this device in all libraries of a folder: its public key.
pub fn device_id(directory: &Path) -> Result<String> {
    let devices = Devices::open(&directory.join("devices.db"))?;
    Ok(devices.key()?.public().to_string())
}

/// Keeps the libraries in a folder the same as on all paired devices. Functions that wait
/// block, until `stop` ends them.
pub struct Sync {
    inner: Arc<Inner>,
    runtime: Runtime,
}

struct Inner {
    directory: PathBuf,
    name: String,
    key: SecretKey,
    devices: Devices,
    session: Mutex<Option<Session>>,
    transfers: Mutex<HashMap<String, Transfer>>,
    find: Mutex<Find>,
    uses_internet: AtomicBool,
    /// What each device has of each library, so nothing goes back to where it came from.
    known: Mutex<HashMap<(String, String), Have>>,
    /// Tells that a library has new changes.
    changed: watch::Sender<()>,
    /// Tells that trying to connect again is worth it.
    awake: watch::Sender<()>,
    stop: Mutex<CancellationToken>,
    offer: Mutex<CancellationToken>,
}

#[derive(Deserialize)]
#[serde(tag = "call", rename_all = "snake_case")]
enum Call {
    Start,
    Stop,
    NetworkChanged,
    Pair {
        code: String,
    },
    Set {
        library: String,
        changes: Vec<Change>,
    },
    Changes {
        library: String,
        after: Have,
        timeout: u64,
    },
    ShareFile {
        path: PathBuf,
    },
    FetchFile {
        sha256: String,
        target: PathBuf,
    },
    Progress {
        sha256: String,
    },
    Cancel {
        sha256: String,
    },
    Devices,
    Remove {
        device: String,
    },
}

impl Sync {
    pub fn open(directory: &Path, device_name: &str) -> Result<Sync> {
        std::fs::create_dir_all(directory)?;
        let devices = Devices::open(&directory.join("devices.db"))?;
        let inner = Inner {
            directory: directory.to_owned(),
            name: device_name.to_owned(),
            key: devices.key()?,
            devices,
            session: Mutex::default(),
            transfers: Mutex::default(),
            find: Mutex::new(Arc::new(|_| None)),
            uses_internet: AtomicBool::new(true),
            known: Mutex::default(),
            changed: watch::Sender::default(),
            awake: watch::Sender::default(),
            stop: Mutex::default(),
            offer: Mutex::default(),
        };
        Ok(Sync {
            inner: Arc::new(inner),
            runtime: Runtime::new()?,
        })
    }

    /// All functions an app needs, with JSON: `{"call": "remove", "device": "7f3a…"}`
    /// answers `{"ok": null}` or `{"error": "storage"}`.
    pub fn call(&self, request: &str) -> String {
        let answer = match self.answer(request) {
            Ok(value) => json!({ "ok": value }),
            Err(error) => match error.downcast_ref::<Error>() {
                Some(word) => json!({ "error": word.to_string() }),
                None => json!({ "error": "storage" }),
            },
        };
        answer.to_string()
    }

    fn answer(&self, request: &str) -> Result<Value> {
        Ok(match serde_json::from_str(request)? {
            Call::Start => json!(self.start()?),
            Call::Stop => json!(self.stop()),
            Call::NetworkChanged => json!(self.network_changed()),
            Call::Pair { code } => {
                let (device, libraries) = self.pair(&code)?;
                json!({ "device": device, "libraries": libraries })
            }
            Call::Set { library, changes } => json!(self.set(&library, changes)?),
            Call::Changes {
                library,
                after,
                timeout,
            } => {
                let timeout = Duration::from_millis(timeout);
                let (changes, after) = self.changes(&library, after, timeout)?;
                json!({ "changes": changes, "after": after })
            }
            Call::ShareFile { path } => json!(self.share_file(&path)?),
            Call::FetchFile { sha256, target } => {
                json!(self.fetch_file(&sha256, &target)?)
            }
            Call::Progress { sha256 } => json!(self.progress(&sha256)),
            Call::Cancel { sha256 } => json!(self.cancel(&sha256)),
            Call::Devices => json!(self.devices()?),
            Call::Remove { device } => json!(self.remove(&device)?),
        })
    }

    /// Without the internet, devices only meet in the local network. Applies to the next
    /// `offer` and `start`, because an open endpoint keeps its relays and port mapping.
    pub fn use_internet(&self, is_on: bool) {
        self.inner.uses_internet.store(is_on, Ordering::Relaxed);
    }

    /// Stays connected to all paired devices.
    pub fn start(&self) -> Result<()> {
        self.runtime.block_on(self.inner.clone().start())
    }

    pub fn stop(&self) {
        std::mem::take(&mut *lock(&self.inner.stop)).cancel();
        let session = lock(&self.inner.session).take();
        if let Some(session) = session {
            self.runtime.block_on(session.endpoint.close());
        }
    }

    /// Tries again at once.
    pub fn network_changed(&self) {
        if let Some(endpoint) = self.inner.endpoint() {
            self.runtime.block_on(endpoint.network_change());
        }
        self.inner.awake.send_replace(());
    }

    /// Shows a code and waits for one device. `choose` gets its name and returns the
    /// libraries it may use, or none to refuse it. It may block while the user thinks.
    pub fn offer(
        &self,
        show: impl FnOnce(&str),
        choose: impl FnOnce(&str) -> Vec<Library>,
    ) -> Result<()> {
        let cancel = lock(&self.inner.stop).child_token();
        *lock(&self.inner.offer) = cancel.clone();
        self.runtime
            .block_on(self.inner.offer(show, choose, cancel))
    }

    /// Ends the offer that waits, at the latest when its `choose` returns.
    pub fn cancel_offer(&self) {
        lock(&self.inner.offer).cancel();
    }

    /// Pairs by the code of another device. Returns its name and the libraries it shares.
    pub fn pair(&self, code: &str) -> Result<(String, Vec<Library>)> {
        self.wait(self.inner.pair(code))
    }

    /// Records changes made on this device, all or none.
    pub fn set(&self, library: &str, changes: Vec<Change>) -> Result<()> {
        ensure!(!self.inner.devices.is_read_only(library)?, Error::ReadOnly);
        self.inner.store(library)?.set(changes)?;
        self.library_changed();
        Ok(())
    }

    /// For an app that writes to the `Store` of a library itself: call it after each
    /// write, so other devices get the changes.
    pub fn library_changed(&self) {
        self.inner.changed.send_replace(());
    }

    /// Waits for changes of other devices. Returns up to 1,000 and the next `after`.
    pub fn changes(
        &self,
        library: &str,
        mut after: Have,
        limit: Duration,
    ) -> Result<(Vec<Change>, Have)> {
        let own = self.inner.store(library)?.device()?;
        // A restored library gets changes again that it already had once.
        if after
            .iter()
            .any(|(it, last)| *last == i64::MAX && *it != own)
        {
            after.clear();
        }
        after.insert(own, i64::MAX);
        let changes = self.wait(async {
            let changes = timeout(limit, self.inner.wait_for_changes(library, &after));
            changes.await.unwrap_or(Ok(Vec::new()))
        })?;

        advance(&mut after, &changes);
        let changes = changes.into_iter();
        let changes = changes.map(|Stamped { item, set, .. }| Change {
            item,
            set,
            time: None,
        });
        Ok((changes.collect(), after))
    }

    pub fn devices(&self) -> Result<Vec<Device>> {
        let session = lock(&self.inner.session);
        let devices = self.inner.devices.list()?.into_iter();
        Ok(devices
            .map(|(id, name, seen)| {
                let peer = session.as_ref().and_then(|session| session.peers.get(&id));
                let connected = peer.is_some_and(|peer| peer.is_connected());
                Device {
                    connected,
                    seen: if connected { now() } else { seen },
                    clock_off: peer.is_some_and(|peer| peer.clock_off),
                    id,
                    name,
                }
            })
            .collect())
    }

    /// Ends all access of a device.
    pub fn remove(&self, device: &str) -> Result<()> {
        self.inner.devices.remove(device)?;
        if let Some(session) = &mut *lock(&self.inner.session) {
            session.peers.remove(device);
        }
        Ok(())
    }

    fn wait<T>(&self, work: impl Future<Output = Result<T>>) -> Result<T> {
        let stop = lock(&self.inner.stop).clone();
        self.runtime.block_on(async {
            match stop.run_until_cancelled(work).await {
                Some(result) => result,
                None => bail!(Error::Cancelled),
            }
        })
    }
}

impl Inner {
    fn store(&self, library: &str) -> Result<Store> {
        // The id can come from another device and becomes the name of a file.
        let is_safe = |byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f' | b'-');
        let is_valid = (1..=64).contains(&library.len()) && library.bytes().all(is_safe);
        ensure!(is_valid, "{library:?} is no id of a library");

        let path = self.directory.join(format!("{library}.db"));
        Store::open(&path, &self.key.public().to_string())
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .expect("no thread panics while it holds a lock")
}

fn now() -> i64 {
    let since = SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default();
    since.as_millis() as i64
}
