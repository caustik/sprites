//! One ring of desktops. Only the relay chooses a neighbour.

#![forbid(unsafe_code)]

mod client;
mod server;
#[cfg(test)]
mod tests;

pub use client::{Client, Connection, Endpoint};
pub use server::{serve, serve_hosted, serve_with_delay};

use std::time::Duration;

use anyhow::{Result, bail, ensure};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sprites::Flight;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio::time::{Instant, Interval, MissedTickBehavior, interval_at, timeout};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::{Message, protocol::WebSocketConfig};

const PATH: &str = "/v2";
// Negotiated once during the existing upgrade. No inventory or per-throw handshake.
const LIBRARY: &str = "sprites-library";
const TIMEOUT: Duration = Duration::from_secs(5);
const HEARTBEAT: Duration = Duration::from_secs(15);
type Socket<S = TcpStream> = WebSocketStream<S>;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
enum Request {
    Watch,
    Throw(Flight),
    Sync,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
enum Reply {
    Joined,
    Online { count: usize },
    Arrival(Flight),
    Synced,
}

fn limits() -> WebSocketConfig {
    WebSocketConfig::default().read_buffer_size(4096).write_buffer_size(0).max_message_size(Some(1024)).max_frame_size(Some(1024))
}

async fn send(socket: &mut Socket<impl AsyncRead + AsyncWrite + Unpin>, value: &impl Serialize) -> Result<()> {
    let text = serde_json::to_string(value)?;
    timeout(TIMEOUT, socket.send(Message::Text(text.into()))).await??;
    Ok(())
}

// Each event spends one interval. Idle time restores up to a burst of credit.
#[derive(Default)]
struct Budget(Option<Instant>);

impl Budget {
    fn take(&mut self, interval: Duration, burst: u32) -> bool {
        let now = Instant::now();
        let next = self.0.unwrap_or(now).max(now) + interval;
        if next > now + interval * burst {
            return false;
        }
        self.0 = Some(next);
        true
    }
}

// These probes run on the socket task, even if the desktop has no windows
// or is waiting in a native menu. They never reach the simulation.
#[derive(Default)]
struct Heartbeat {
    pending: Option<[u8; 8]>,
    frames: Budget,
}

impl Heartbeat {
    fn clock() -> Interval {
        let mut clock = interval_at(Instant::now() + HEARTBEAT, HEARTBEAT);
        clock.set_missed_tick_behavior(MissedTickBehavior::Delay);
        clock
    }

    async fn probe(&mut self, socket: &mut Socket<impl AsyncRead + AsyncWrite + Unpin>) -> Result<()> {
        ensure!(self.pending.is_none(), "peer stopped answering pings");
        let nonce = rand::random();
        self.pending = Some(nonce);
        timeout(TIMEOUT, socket.send(Message::Ping(nonce.to_vec().into()))).await??;
        Ok(())
    }

    async fn read<T: DeserializeOwned>(&mut self, socket: &mut Socket<impl AsyncRead + AsyncWrite + Unpin>) -> Result<T> {
        while let Some(message) = socket.next().await {
            ensure!(self.frames.take(Duration::from_millis(4), 512), "too many messages");
            match message? {
                Message::Text(text) => return Ok(serde_json::from_str(&text)?),
                // Tungstenite queues the pong and flushes it on the next read or write.
                Message::Ping(_) => {}
                Message::Pong(payload) => {
                    if self.pending.as_ref().is_some_and(|nonce| nonce == payload.as_ref()) {
                        self.pending = None;
                    }
                }
                Message::Close(_) => break,
                _ => bail!("expected a text message"),
            }
        }
        bail!("relay connection closed")
    }
}

async fn read<T: DeserializeOwned>(socket: &mut Socket<impl AsyncRead + AsyncWrite + Unpin>) -> Result<T> {
    Heartbeat::default().read(socket).await
}
