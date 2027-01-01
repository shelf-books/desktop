// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use crate::{
    Error, Inner, Sync,
    connection::{Request, receive_message, send_message},
    lock,
};
use anyhow::{Result, bail, ensure};
use iroh::endpoint::{Connection, SendStream};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, SeekFrom, Write},
    marker,
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::{
    io::{AsyncReadExt, AsyncSeekExt},
    task::spawn_blocking,
};
use tokio_util::sync::CancellationToken;

const FILE_LIMIT: u64 = 4 << 30;
const CHUNK: usize = 64 << 10;

/// Bytes that have arrived, and of how many.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct Progress {
    pub done: u64,
    pub size: u64,
}

#[derive(Default)]
pub struct Transfer {
    progress: Progress,
    cancel: CancellationToken,
}

pub type Find = Arc<dyn Fn(&str) -> Option<PathBuf> + Send + marker::Sync>;

#[derive(Serialize, Deserialize)]
struct Size {
    size: u64,
}

impl Sync {
    /// Offers a book or cover to the devices that share its library. Returns its hash.
    pub fn share_file(&self, path: &Path) -> Result<String> {
        let sha256 = hash(path)?;
        self.inner.devices.add_file(&sha256, path)?;
        Ok(sha256)
    }

    /// `find` gets the hash of a book or cover that was not shared or has moved, and
    /// returns where it is. It may be slow.
    pub fn find_files_with(
        &self,
        find: impl Fn(&str) -> Option<PathBuf> + Send + marker::Sync + 'static,
    ) {
        *lock(&self.inner.find) = Arc::new(find);
    }

    /// Gets a file from any connected device. Continues where an earlier try stopped.
    pub fn fetch_file(&self, sha256: &str, target: &Path) -> Result<()> {
        let transfer = Transfer::default();
        let cancel = transfer.cancel.clone();
        lock(&self.inner.transfers).insert(sha256.to_owned(), transfer);

        let result = self.wait(async {
            let fetch = cancel.run_until_cancelled(self.inner.fetch(sha256, target));
            fetch.await.unwrap_or_else(|| bail!(Error::Cancelled))
        });
        lock(&self.inner.transfers).remove(sha256);
        result
    }

    pub fn progress(&self, sha256: &str) -> Option<Progress> {
        let transfers = lock(&self.inner.transfers);
        transfers.get(sha256).map(|transfer| transfer.progress)
    }

    pub fn cancel(&self, sha256: &str) {
        if let Some(transfer) = lock(&self.inner.transfers).get(sha256) {
            transfer.cancel.cancel();
        }
    }
}

impl Inner {
    pub async fn send_file(
        &self,
        device: &str,
        sha256: &str,
        from: u64,
        send: &mut SendStream,
    ) -> Result<()> {
        ensure!(self.may_get(device, sha256)?, Error::NotFound);
        let path = self.find_file(sha256).await?.ok_or(Error::NotFound)?;

        let mut file = tokio::fs::File::open(path).await?;
        let size = file.metadata().await?.len();
        send_message(send, &Size { size }).await?;
        file.seek(SeekFrom::Start(from)).await?;

        let mut buffer = vec![0; CHUNK];
        while self.devices.is_paired(device)? {
            let length = file.read(&mut buffer).await?;
            if length == 0 {
                break;
            }
            send.write_all(&buffer[..length]).await?;
        }
        Ok(())
    }

    async fn find_file(&self, sha256: &str) -> Result<Option<PathBuf>> {
        let known = self.devices.file(sha256)?;
        if known.as_ref().is_some_and(|path| path.is_file()) {
            return Ok(known);
        }

        let find = lock(&self.find).clone();
        let sha256 = sha256.to_owned();
        Ok(spawn_blocking(move || find(&sha256)).await?)
    }

    fn may_get(&self, device: &str, sha256: &str) -> Result<bool> {
        for library in self.devices.libraries(device)? {
            if self.store(&library)?.has_file(sha256)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    async fn fetch(&self, sha256: &str, target: &Path) -> Result<()> {
        let mut part = target.as_os_str().to_owned();
        part.push(".part");
        let part = PathBuf::from(part);

        let connections = self.connections();
        ensure!(!connections.is_empty(), Error::Offline);
        let mut result = Error::NotFound;

        for connection in connections {
            match self.download(&connection, sha256, &part).await {
                Ok(()) if hash(&part)? == sha256 => return Ok(fs::rename(part, target)?),
                Ok(()) => fs::remove_file(&part)?,
                Err(error) => {
                    if error.downcast::<Error>()? == Error::Offline {
                        result = Error::Offline;
                    }
                }
            }
        }
        bail!(result)
    }

    async fn download(
        &self,
        connection: &Connection,
        sha256: &str,
        part: &Path,
    ) -> Result<()> {
        // Files of tokio can still write after a cancelled download, into the next one.
        let mut file = File::options().create(true).append(true).open(part)?;
        let mut done = file.metadata()?.len();

        let request = Request::File {
            sha256: sha256.to_owned(),
            from: done,
        };
        let (mut send, mut receive) =
            connection.open_bi().await.or(Err(Error::Offline))?;
        send_message(&mut send, &request)
            .await
            .or(Err(Error::Offline))?;

        let Ok(Size { size }) = receive_message(&mut receive, CHUNK).await else {
            let lost = connection.close_reason().is_some();
            bail!(if lost {
                Error::Offline
            } else {
                Error::NotFound
            });
        };
        ensure!(size <= FILE_LIMIT, Error::NotFound);

        while done < size {
            self.report(sha256, Progress { done, size });
            let rest = CHUNK.min((size - done) as usize);
            let chunk = receive.read_chunk(rest).await.or(Err(Error::Offline))?;
            let chunk = chunk.ok_or(Error::Offline)?;
            file.write_all(&chunk)?;
            done += chunk.len() as u64;
        }
        Ok(file.sync_all()?)
    }

    fn report(&self, sha256: &str, progress: Progress) {
        if let Some(transfer) = lock(&self.transfers).get_mut(sha256) {
            transfer.progress = progress;
        }
    }
}

fn hash(path: &Path) -> Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; CHUNK];
    loop {
        let length = file.read(&mut buffer)?;
        if length == 0 {
            break;
        }
        hasher.update(&buffer[..length]);
    }
    let bytes = hasher.finalize();
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}
