// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use crate::{
    Error, Inner, Library,
    connection::{address, receive_message, send_message},
};
use anyhow::{Result, bail, ensure};
use argon2::{Algorithm, Argon2, Params, Version};
use iroh::{
    Endpoint, EndpointId, SecretKey, Signature,
    endpoint::{Connection, RecvStream, SendStream},
};
use serde::{Deserialize, Serialize};
use std::{sync::Arc, time::Duration};
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;

const PROTOCOL: &[u8] = b"shelf/pair/1";
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const CODE_LENGTH: usize = 12;
const VALID: Duration = Duration::from_secs(5 * 60);
const ANSWER: Duration = Duration::from_secs(20);
const WRONG_ATTEMPTS: usize = 10;
const MESSAGE_LIMIT: usize = 64 << 10;

#[derive(Serialize, Deserialize)]
struct Hello {
    id: EndpointId,
    name: String,

    /// Shows that the phone knows the code. Relays and the local network see the
    /// temporary key, so being able to connect to it shows nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    proof: Option<Signature>,
}

#[derive(Serialize, Deserialize)]
struct Libraries {
    libraries: Vec<Library>,
}

struct Guest {
    connection: Connection,
    send: SendStream,
    id: EndpointId,
    name: String,
}

impl Inner {
    pub async fn offer(
        self: &Arc<Self>,
        show: impl FnOnce(&str),
        choose: impl FnOnce(&str) -> Vec<Library>,
        cancel: CancellationToken,
    ) -> Result<()> {
        let random: [u8; CODE_LENGTH] = rand::random();
        let code = random.map(|byte| ALPHABET[byte as usize % 32] as char);
        let key = temporary_key(&String::from_iter(code));
        let endpoint = self.bind(key.clone(), PROTOCOL).await?;
        show(
            &code
                .chunks(4)
                .map(String::from_iter)
                .collect::<Vec<_>>()
                .join("-"),
        );

        let guest = timeout(VALID, self.wait_for_guest(&endpoint, &key));
        let result = match cancel.run_until_cancelled(guest).await {
            Some(Ok(Some(guest))) => self.welcome(guest, choose, &cancel).await,
            Some(_) => Err(Error::WrongCode.into()),
            None => Err(Error::Cancelled.into()),
        };
        endpoint.close().await;
        result
    }

    pub async fn pair(self: &Arc<Self>, code: &str) -> Result<(String, Vec<Library>)> {
        let key = temporary_key(&normalize(code)?);
        let running = self.endpoint();
        let endpoint = match &running {
            Some(endpoint) => endpoint.clone(),
            None => self.bind(self.key.clone(), PROTOCOL).await?,
        };

        let result = self.join(&endpoint, &key).await;
        if running.is_none() {
            endpoint.close().await;
        }
        result
    }

    async fn wait_for_guest(
        &self,
        endpoint: &Endpoint,
        key: &SecretKey,
    ) -> Option<Guest> {
        for _ in 0..WRONG_ATTEMPTS {
            let incoming = endpoint.accept().await?;
            let guest = timeout(ANSWER, async {
                let connection = incoming.await?;
                let (mut send, mut receive) = connection.accept_bi().await?;
                let hello: Hello = receive_message(&mut receive, MESSAGE_LIMIT).await?;

                let id = connection.remote_id();
                let proof = hello.proof.ok_or(Error::WrongCode)?;
                key.public().verify(&proof_of(id), &proof)?;
                send_message(&mut send, &self.hello(None)).await?;
                Ok(Guest {
                    connection,
                    send,
                    id,
                    name: printable(&hello.name),
                })
            });
            if let Ok(Ok::<_, anyhow::Error>(guest)) = guest.await {
                return Some(guest);
            }
        }
        None
    }

    async fn welcome(
        self: &Arc<Self>,
        mut guest: Guest,
        choose: impl FnOnce(&str) -> Vec<Library>,
        cancel: &CancellationToken,
    ) -> Result<()> {
        let libraries = choose(&guest.name);
        let refusal = if cancel.is_cancelled() {
            Some(Error::Cancelled)
        } else if guest.connection.close_reason().is_some() {
            // Otherwise a phone that gave up would stay in the list of devices.
            Some(Error::Offline)
        } else {
            libraries.is_empty().then_some(Error::Refused)
        };

        let id = guest.id.to_string();
        if refusal.is_none() {
            self.devices.add(&id, &guest.name, &libraries, false)?;
            send_message(&mut guest.send, &Libraries { libraries }).await?;
        }

        // Closing here could lose the answer, so the phone closes once it has it.
        guest.send.finish().ok();
        let _ = timeout(ANSWER, guest.connection.closed()).await;
        if let Some(refusal) = refusal {
            bail!(refusal);
        }
        self.stay_connected(&id)
    }

    async fn join(
        self: &Arc<Self>,
        endpoint: &Endpoint,
        key: &SecretKey,
    ) -> Result<(String, Vec<Library>)> {
        let greeting = timeout(ANSWER, self.greet(endpoint, key)).await;
        let Ok(Ok((connection, mut receive, hello))) = greeting else {
            bail!(Error::WrongCode);
        };
        let answer = receive_message(&mut receive, MESSAGE_LIMIT).await;
        let Libraries { libraries } = answer.or(Err(Error::Refused))?;
        for library in &libraries {
            self.store(&library.id)?;
        }

        let id = hello.id.to_string();
        let name = printable(&hello.name);
        self.devices.add(&id, &name, &libraries, true)?;
        connection.close(0u32.into(), b"");
        self.stay_connected(&id)?;
        Ok((name, libraries))
    }

    async fn greet(
        &self,
        endpoint: &Endpoint,
        key: &SecretKey,
    ) -> Result<(Connection, RecvStream, Hello)> {
        let connection = endpoint.connect(address(key.public()), PROTOCOL).await?;
        let (mut send, mut receive) = connection.open_bi().await?;
        let proof = key.sign(&proof_of(self.key.public()));
        send_message(&mut send, &self.hello(Some(proof))).await?;

        let hello = receive_message(&mut receive, MESSAGE_LIMIT).await?;
        Ok((connection, receive, hello))
    }

    fn hello(&self, proof: Option<Signature>) -> Hello {
        Hello {
            id: self.key.public(),
            name: self.name.clone(),
            proof,
        }
    }
}

fn proof_of(id: EndpointId) -> Vec<u8> {
    format!("shelf pairing 1 {id}").into_bytes()
}

fn printable(name: &str) -> String {
    name.chars()
        .filter(|letter| !letter.is_control())
        .take(64)
        .collect()
}

/// Accepts what people type and the address in the QR code.
fn normalize(code: &str) -> Result<String> {
    let code = code.rsplit('#').next().unwrap_or_default();
    let code = code.split('&').next().unwrap_or_default();
    let code: String = code
        .chars()
        .filter(|letter| *letter != '-' && !letter.is_whitespace())
        .map(|letter| match letter.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            letter => letter,
        })
        .collect();

    let is_valid = code.bytes().all(|byte| ALPHABET.contains(&byte));
    ensure!(is_valid && code.len() == CODE_LENGTH, Error::WrongCode);
    Ok(code)
}

pub fn temporary_key(code: &str) -> SecretKey {
    let parameters = Params::new(64 << 10, 3, 1, Some(32)).expect("they are in range");
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, parameters);
    let mut key = [0; 32];
    argon2
        .hash_password_into(code.as_bytes(), b"shelf pairing 1", &mut key)
        .expect("the lengths are in range");
    SecretKey::from_bytes(&key)
}
