// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use crate::{Error, Have, Inner, Stamped, lock};
use anyhow::{Result, ensure};
use iroh::{
    Endpoint, EndpointAddr, EndpointId, RelayConfig, RelayMap, RelayMode, RelayUrl,
    SecretKey,
    address_lookup::MemoryLookup,
    endpoint::{Connection, Incoming, PortmapperConfig, RecvStream, SendStream, presets},
};
use iroh_mdns_address_lookup::MdnsAddressLookup;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::HashMap,
    sync::{Arc, LazyLock, atomic::Ordering},
    time::{Duration, Instant},
};
use tokio::{select, task::AbortHandle, task::JoinSet, time::sleep};

const PROTOCOL: &[u8] = b"shelf/sync/1";
const MESSAGE_LIMIT: usize = 16 << 20;
const REQUEST_LIMIT: usize = 1 << 20;
const LONGEST_WAIT: Duration = Duration::from_secs(5 * 60);

const IS_TEST: bool = cfg!(any(test, feature = "test-support"));
/// Instead of relays and mDNS, so tests need no network.
static ADDRESSES: LazyLock<MemoryLookup> = LazyLock::new(MemoryLookup::new);

pub struct Session {
    pub endpoint: Endpoint,
    pub peers: HashMap<String, Peer>,
}

pub struct Peer {
    task: AbortHandle,
    connection: Option<Connection>,
    pub clock_off: bool,
}

impl Peer {
    pub fn is_connected(&self) -> bool {
        let connection = self.connection.as_ref();
        connection.is_some_and(|connection| connection.close_reason().is_none())
    }
}

impl Drop for Peer {
    fn drop(&mut self) {
        self.task.abort();
        if let Some(connection) = &self.connection {
            connection.close(0u32.into(), b"");
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "get", rename_all = "lowercase")]
pub enum Request {
    Changes { library: String, have: Have },
    File { sha256: String, from: u64 },
}

#[derive(Serialize, Deserialize)]
struct Changes {
    changes: Vec<Stamped>,
}

/// Each device opens a connection to each other one and asks through it. So two paired
/// devices have two connections, and neither has to know which one the other keeps.
impl Inner {
    pub async fn start(self: Arc<Self>) -> Result<()> {
        if self.endpoint().is_some() {
            return Ok(());
        }
        let endpoint = self.bind(self.key.clone(), PROTOCOL).await?;
        let peers = HashMap::new();
        *lock(&self.session) = Some(Session {
            endpoint: endpoint.clone(),
            peers,
        });

        self.spawn(self.clone().listen(endpoint));
        for (device, ..) in self.devices.list()? {
            self.stay_connected(&device)?;
        }
        Ok(())
    }

    pub async fn bind(&self, key: SecretKey, protocol: &[u8]) -> Result<Endpoint> {
        bind(key, protocol, self.uses_internet.load(Ordering::Relaxed)).await
    }

    pub fn endpoint(&self) -> Option<Endpoint> {
        let session = lock(&self.session);
        session.as_ref().map(|session| session.endpoint.clone())
    }

    pub fn connections(&self) -> Vec<Connection> {
        let session = lock(&self.session);
        let peers = session.iter().flat_map(|session| session.peers.values());
        let connected = peers.filter(|peer| peer.is_connected());
        connected
            .filter_map(|peer| peer.connection.clone())
            .collect()
    }

    pub fn stay_connected(self: &Arc<Self>, device: &str) -> Result<()> {
        let id: EndpointId = device.parse()?;
        if let Some(session) = &mut *lock(&self.session) {
            let task = self.spawn(self.clone().reconnect(session.endpoint.clone(), id));
            let peer = Peer {
                task,
                connection: None,
                clock_off: false,
            };
            session.peers.insert(device.to_owned(), peer);
        }
        Ok(())
    }

    /// Waits until this device has changes that are not in `have`.
    pub async fn wait_for_changes(
        &self,
        library: &str,
        have: &Have,
    ) -> Result<Vec<Stamped>> {
        let mut changed = self.changed.subscribe();
        loop {
            let changes = self.store(library)?.missing(have, 1000)?;
            if !changes.is_empty() {
                return Ok(changes);
            }
            changed.changed().await?;
        }
    }

    fn spawn<T: Send + 'static>(
        &self,
        work: impl Future<Output = T> + Send + 'static,
    ) -> AbortHandle {
        let stop = lock(&self.stop).clone();
        tokio::spawn(stop.run_until_cancelled_owned(work)).abort_handle()
    }

    async fn reconnect(self: Arc<Self>, endpoint: Endpoint, device: EndpointId) {
        let mut awake = self.awake.subscribe();
        let mut wait = Duration::from_secs(1);
        loop {
            let start = Instant::now();
            let result = self.clone().ask(&endpoint, device).await;
            let has_failed = result.is_err();
            let clock_off =
                result.is_err_and(|error| error.downcast_ref() == Some(&Error::ClockOff));
            self.change_peer(device, |peer| peer.clock_off = clock_off);

            // A connection that never lasts would otherwise be tried every second.
            if start.elapsed() > Duration::from_secs(60) {
                wait = Duration::from_secs(1);
            }
            select! {
                _ = sleep(wait) => wait = LONGEST_WAIT.min(wait * 2),
                // Otherwise two devices that both fail would wake each other forever.
                _ = awake.changed(), if !has_failed => wait = Duration::from_secs(1),
            }
        }
    }

    /// Asks a device for its changes as long as the connection lasts. A device that is
    /// not there is no error.
    async fn ask(self: Arc<Self>, endpoint: &Endpoint, device: EndpointId) -> Result<()> {
        let Ok(connection) = endpoint.connect(address(device), PROTOCOL).await else {
            return Ok(());
        };
        let id = device.to_string();
        self.change_peer(device, |peer| peer.connection = Some(connection.clone()));

        let mut libraries = JoinSet::new();
        for library in self.devices.sources(&id)? {
            let connection = connection.clone();
            libraries.spawn(self.clone().pull(connection, id.clone(), library));
        }
        let result = select! {
            Some(result) = libraries.join_next() => result?,
            _ = connection.closed() => Ok(()),
        };
        self.devices.saw(&id)?;
        if connection.close_reason().is_some() {
            return Ok(());
        }
        connection.close(0u32.into(), b"");
        result
    }

    async fn pull(
        self: Arc<Self>,
        connection: Connection,
        device: String,
        library: String,
    ) -> Result<()> {
        let mut changed = self.changed.subscribe();
        let name = self.store(&library)?.device()?;
        let is_restored = async {
            while self.store(&library)?.device()? == name {
                changed.changed().await?;
            }
            Ok(())
        };
        select! {
            result = self.take_changes(connection, device, &library) => result,
            // Then it lacks what was sent before, so it has to ask again.
            result = is_restored => result,
        }
    }

    async fn take_changes(
        &self,
        connection: Connection,
        device: String,
        library: &str,
    ) -> Result<()> {
        let store = self.store(library)?;
        let have = store.have()?;
        let (mut send, mut receive) = connection.open_bi().await?;
        let request = Request::Changes {
            library: library.into(),
            have,
        };
        send_message(&mut send, &request).await?;

        loop {
            let message = receive_message(&mut receive, MESSAGE_LIMIT).await?;
            let Changes { mut changes } = message;
            ensure!(
                self.devices
                    .sources(&device)?
                    .iter()
                    .any(|it| it == library),
                Error::Refused
            );

            let readers = self.devices.readers(library)?;
            changes.retain(|change| !readers.contains(&change.device));
            store.merge(&changes)?;

            let key = (device.clone(), library.to_owned());
            advance(lock(&self.known).entry(key).or_default(), &changes);
            self.changed.send_replace(());
        }
    }

    async fn listen(self: Arc<Self>, endpoint: Endpoint) {
        while let Some(incoming) = endpoint.accept().await {
            self.spawn(self.clone().serve(incoming));
        }
    }

    async fn serve(self: Arc<Self>, incoming: Incoming) -> Result<()> {
        let connection = incoming.await?;
        let device = connection.remote_id().to_string();
        if self.devices.is_paired(&device)? {
            self.awake.send_replace(());
        }
        while self.devices.is_paired(&device)? {
            let (send, receive) = connection.accept_bi().await?;
            let answer = self.clone().answer(device.clone(), send, receive);
            let connection = connection.clone();
            self.spawn(async move {
                select! {
                    _ = answer => {}
                    _ = connection.closed() => {}
                }
            });
        }
        connection.close(1u32.into(), b"refused");
        Ok(())
    }

    async fn answer(
        self: Arc<Self>,
        device: String,
        mut send: SendStream,
        mut receive: RecvStream,
    ) -> Result<()> {
        match receive_message(&mut receive, REQUEST_LIMIT).await? {
            Request::Changes { library, have } => {
                self.send_changes(&device, library, have, &mut send).await
            }
            Request::File { sha256, from } => {
                self.send_file(&device, &sha256, from, &mut send).await
            }
        }
    }

    async fn send_changes(
        &self,
        device: &str,
        library: String,
        mut have: Have,
        send: &mut SendStream,
    ) -> Result<()> {
        ensure!(self.devices.may_see(device, &library)?, Error::Refused);
        let key = (device.to_owned(), library.clone());
        lock(&self.known).insert(key.clone(), have.clone());

        loop {
            let mut changes = self.wait_for_changes(&library, &have).await?;
            ensure!(self.devices.may_see(device, &library)?, Error::Refused);
            advance(&mut have, &changes);

            if let Some(known) = lock(&self.known).get(&key) {
                changes.retain(|change| known.get(&change.device) < Some(&change.number));
            }
            if !changes.is_empty() {
                send_message(send, &Changes { changes }).await?;
            }
        }
    }

    fn change_peer(&self, device: EndpointId, change: impl FnOnce(&mut Peer)) {
        let mut session = lock(&self.session);
        let peers = session.as_mut().map(|session| &mut session.peers);
        if let Some(peer) = peers.and_then(|peers| peers.get_mut(&device.to_string())) {
            change(peer);
        }
    }
}

pub fn advance(have: &mut Have, changes: &[Stamped]) {
    for change in changes {
        let highest = have.entry(change.device.clone()).or_default();
        *highest = change.number.max(*highest);
    }
}

pub async fn send_message(
    stream: &mut SendStream,
    message: &impl Serialize,
) -> Result<()> {
    let bytes = serde_json::to_vec(message)?;
    ensure!(bytes.len() <= MESSAGE_LIMIT, "message is too large");
    stream
        .write_all(&(bytes.len() as u32).to_be_bytes())
        .await?;
    Ok(stream.write_all(&bytes).await?)
}

pub async fn receive_message<T: DeserializeOwned>(
    stream: &mut RecvStream,
    limit: usize,
) -> Result<T> {
    let mut length = [0; 4];
    stream.read_exact(&mut length).await?;
    let length = u32::from_be_bytes(length) as usize;
    ensure!(length <= limit, "message is too large");

    let mut bytes = vec![0; length];
    stream.read_exact(&mut bytes).await?;
    Ok(serde_json::from_slice(&bytes)?)
}

/// With all relays, because the other device can be at any of them. An endpoint without
/// relays ignores them.
pub fn address(device: EndpointId) -> EndpointAddr {
    let relays: Vec<_> = relays().urls();
    relays
        .into_iter()
        .fold(device.into(), EndpointAddr::with_relay_url)
}

pub async fn bind(
    key: SecretKey,
    protocol: &[u8],
    uses_internet: bool,
) -> Result<Endpoint> {
    let (relay_mode, port_mapping) = match uses_internet && !IS_TEST {
        true => (RelayMode::Custom(relays()), PortmapperConfig::default()),
        false => (RelayMode::Disabled, PortmapperConfig::Disabled),
    };
    let endpoint = Endpoint::builder(presets::Minimal)
        .secret_key(key)
        .alpns(vec![protocol.to_vec()])
        .relay_mode(relay_mode)
        .portmapper_config(port_mapping)
        .bind()
        .await?;

    if IS_TEST {
        ADDRESSES.add_endpoint_info(endpoint.addr());
        endpoint.address_lookup()?.add(ADDRESSES.clone());
        return Ok(endpoint);
    }

    // Without permission for the local network, the internet is still there.
    let local = MdnsAddressLookup::builder().service_name("shelf");
    if let Ok(local) = local.build(endpoint.id()) {
        endpoint.address_lookup()?.add(local);
    }
    Ok(endpoint)
}

fn relays() -> RelayMap {
    let url = |address: &str| -> RelayUrl { address.parse().expect("it is an address") };
    let own = RelayConfig::new(url("https://shlf.bid/"), None).with_auth_token("shelf");

    ["use1-1", "usw1-1", "euc1-1", "aps1-1"]
        .map(|name| url(&format!("https://{name}.relay.n0.iroh.link/")).into())
        .into_iter()
        .chain([own])
        .collect()
}
