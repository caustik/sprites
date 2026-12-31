//! Route each flight once, using the neighbours present when it arrives.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Mutex, mpsc, watch};
use tokio::task::JoinSet;
use tokio::time::{interval, timeout};
use tokio_tungstenite::tungstenite::handshake::machine::TryParse;
use tokio_tungstenite::tungstenite::handshake::server::{Request as Upgrade, Response, create_response, write_response};
use tokio_tungstenite::tungstenite::http::{HeaderValue, StatusCode};
use tokio_tungstenite::tungstenite::protocol::Role;

use super::{Budget, Heartbeat, LIBRARY, PATH, Reply, Request, Socket, TIMEOUT, limits, send};

const BURST: u32 = 16;

struct Peer {
    library: bool,
    outgoing: Budget,
    incoming: Budget,
    out: mpsc::Sender<Reply>,
}

#[derive(Default)]
struct Ring {
    serial: u64,
    peers: BTreeMap<u64, Peer>,
    online: watch::Sender<usize>,
    membership_changed: bool,
    stopping: bool,
}

impl Ring {
    fn join(&mut self, out: mpsc::Sender<Reply>, library: bool) -> (u64, watch::Receiver<usize>) {
        self.serial += 1;
        self.peers.insert(self.serial, Peer { library, outgoing: Budget::default(), incoming: Budget::default(), out });
        self.membership_changed = true;
        (self.serial, self.online.subscribe())
    }

    fn leave(&mut self, id: u64) {
        if self.peers.remove(&id).is_some() {
            self.membership_changed = true;
        }
    }

    // Serial numbers preserve join order even after gaps open up. Walk from
    // the sender in the shorter direction, at most three steps for a corner.
    fn neighbour(&self, id: u64, offset: usize) -> Option<u64> {
        let mut ring = self.peers.range(id..).chain(self.peers.range(..id));
        let back = self.peers.len() - offset;
        let peer = if offset <= back { ring.nth(offset) } else { ring.nth_back(back - 1) };
        peer.map(|(&id, _)| id)
    }

    // Dropping a slow peer's sender ends its session without blocking the ring.
    fn queue(&mut self, id: u64, message: Reply) {
        if let Some(peer) = self.peers.get(&id)
            && peer.out.try_send(message).is_err()
        {
            self.leave(id);
        }
    }

    fn handle(&mut self, id: u64, message: Request, watching: &mut bool) -> Result<()> {
        if self.stopping {
            return Ok(());
        }
        let count = self.peers.len();
        let peer = self.peers.get_mut(&id).context("disconnected")?;
        match message {
            Request::Watch => *watching = true,
            Request::Throw(flight) => {
                ensure!(peer.library || flight.legacy(), "unsupported character");
                let offset = flight.offset(count).context("invalid throw")?;
                if !peer.outgoing.take(Duration::from_millis(250), BURST) {
                    return Ok(());
                }
                // A neighbour can leave before the tray count catches up. A corner
                // can also lead back to the sender in a small ring.
                let target = self.neighbour(id, offset).context("missing neighbour")?;
                // All neighbours share the receiving desktop's allowance.
                if let Some(peer) = self.peers.get_mut(&target)
                    && (peer.library || flight.legacy())
                    && peer.incoming.take(Duration::from_millis(125), BURST)
                {
                    self.queue(target, Reply::Arrival(flight));
                }
            }
            Request::Sync => self.queue(id, Reply::Synced),
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum Mode {
    Local(Duration),
    Hosted,
}

impl Mode {
    fn response(self, request: &Upgrade) -> Response {
        let headers = request.headers();
        // The hosted listener belongs behind the router. This header is a protocol check, never an identity.
        let allowed = matches!(self, Self::Local(_)) || headers.get_all("x-forwarded-proto").iter().eq(["https"]);
        let status = if headers.contains_key("transfer-encoding") || headers.get_all("content-length").iter().any(|length| length != "0") {
            StatusCode::BAD_REQUEST
        } else if request.uri() == "/health" && !headers.contains_key("upgrade") {
            StatusCode::OK
        } else if !allowed || request.uri() != PATH || headers.contains_key("origin") {
            StatusCode::FORBIDDEN
        } else if let Ok(mut upgrade) = create_response(request) {
            if headers.get(LIBRARY).is_some_and(|value| value == "1") {
                upgrade.headers_mut().insert(LIBRARY, HeaderValue::from_static("1"));
            }
            return upgrade;
        } else {
            StatusCode::BAD_REQUEST
        };
        Response::builder().status(status).header("Content-Length", 0).header("Connection", "close").body(()).unwrap()
    }

    // Serve one HTTP request. Only a successful WebSocket upgrade joins the ring.
    async fn accept(self, mut stream: TcpStream) -> Result<Option<(Socket, bool)>> {
        let mut reader = BufReader::new((&mut stream).take(16 * 1024));
        let mut bytes = Vec::new();
        while !bytes.ends_with(b"\r\n\r\n") {
            ensure!(reader.read_until(b'\n', &mut bytes).await? != 0, "incomplete request");
        }
        let (used, request) = Upgrade::try_parse(&bytes)?.context("invalid request")?;
        ensure!(used == bytes.len() && reader.buffer().is_empty(), "unexpected data before upgrade");
        let response = self.response(&request);
        bytes.clear();
        write_response(&mut bytes, &response)?;
        stream.write_all(&bytes).await?;
        if response.status() != StatusCode::SWITCHING_PROTOCOLS {
            return Ok(None);
        }
        Ok(Some((Socket::from_raw_socket(stream, Role::Server, Some(limits())).await, response.headers().contains_key(LIBRARY))))
    }
}

async fn session(stream: TcpStream, ring: Arc<Mutex<Ring>>, mode: Mode) -> Result<()> {
    stream.set_nodelay(true)?;
    let Some((mut socket, library)) = timeout(TIMEOUT, mode.accept(stream)).await?? else { return Ok(()) };
    let (out, mut messages) = mpsc::channel(64);
    out.try_send(Reply::Joined)?;
    let (id, mut online) = {
        let mut ring = ring.lock().await;
        ensure!(!ring.stopping, "relay stopping");
        ring.join(out, library)
    };
    let mut watching = false;
    let mut heartbeat = Heartbeat::default();
    let mut clock = Heartbeat::clock();
    let result: Result<()> = async {
        loop {
            tokio::select! {
                _ = clock.tick() => heartbeat.probe(&mut socket).await?,
                message = messages.recv() => match message {
                    Some(reply) => {
                        if let Mode::Local(delay) = mode && !delay.is_zero() {
                            tokio::time::sleep(delay).await;
                        }
                        send(&mut socket, &reply).await?;
                    }
                    None => {
                        timeout(TIMEOUT, socket.close(None)).await??;
                        break;
                    }
                },
                _ = online.changed(), if watching => {
                    let count = *online.borrow_and_update();
                    send(&mut socket, &Reply::Online { count }).await?;
                }
                incoming = heartbeat.read(&mut socket) => ring.lock().await.handle(id, incoming?, &mut watching)?,
            }
        }
        Ok(())
    }
    .await;
    ring.lock().await.leave(id);
    result
}

/// Run one ring until the caller drops this future. Only local loopback listeners are supported.
pub async fn serve(listener: TcpListener) -> Result<()> {
    serve_with_delay(listener, Duration::ZERO).await
}

/// Run a local relay with an artificial delay before each outgoing message.
pub async fn serve_with_delay(listener: TcpListener, delay: Duration) -> Result<()> {
    ensure!(listener.local_addr()?.ip().is_loopback(), "the local relay requires a loopback address");
    run(listener, Mode::Local(delay), std::future::pending()).await
}

/// Serve one ring behind a TLS-terminating router. Drain queued flights on shutdown.
pub async fn serve_hosted(listener: TcpListener, shutdown: impl Future<Output = ()>) -> Result<()> {
    run(listener, Mode::Hosted, shutdown).await
}

async fn run(listener: TcpListener, mode: Mode, shutdown: impl Future<Output = ()>) -> Result<()> {
    tokio::pin!(shutdown);
    let ring = Arc::new(Mutex::new(Ring::default()));
    let mut sessions = JoinSet::new();
    let mut clock = interval(Duration::from_millis(250));
    loop {
        tokio::select! {
            _ = &mut shutdown => break,
            result = listener.accept() => match result {
                Ok((stream, _)) => { sessions.spawn(session(stream, ring.clone(), mode)); }
                Err(error) => {
                    // A transient shortage of file descriptors must not take the whole ring offline.
                    eprintln!("Could not accept a connection: {error}");
                    tokio::time::sleep(clock.period()).await;
                }
            },
            _ = sessions.join_next(), if !sessions.is_empty() => {}
            _ = clock.tick() => {
                let mut ring = ring.lock().await;
                // A burst of joins should produce one tray update for each desktop.
                if std::mem::take(&mut ring.membership_changed) {
                    ring.online.send_replace(ring.peers.len());
                }
            }
        }
    }
    drop(listener);
    {
        let mut ring = ring.lock().await;
        ring.stopping = true;
        // Each writer drains its own queue before closing its socket.
        ring.peers.clear();
    }
    if timeout(TIMEOUT, async { while sessions.join_next().await.is_some() {} }).await.is_err() {
        eprintln!("Relay shutdown timed out with {} connections remaining", sessions.len());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neighbours_wrap_and_skip_departed_members() {
        // Exercise membership independently of the host's available sockets.
        let count = if std::env::var_os("SPRITES_SOAK").is_some() { 1_000_000 } else { 20 };
        let mut ring = Ring::default();
        let (out, _receiver) = mpsc::channel(1);
        let mut order: Vec<_> = (0..count).map(|_| ring.join(out.clone(), true).0).collect();
        for index in [count - 1, count / 2, 0] {
            ring.leave(order.remove(index));
        }
        let n = order.len();
        for i in [0, n / 2, n - 1] {
            for offset in [1, 2, 3, n - 3, n - 2, n - 1] {
                assert_eq!(ring.neighbour(order[i], offset), Some(order[(i + offset) % n]));
            }
        }
    }
}
