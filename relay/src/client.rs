//! A desktop owns its clock. Only the socket task waits for the network.

use std::collections::{HashMap, hash_map::Entry};
use std::net::SocketAddr;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use sprites::{Fingerprint, Flight, Original, Scene, ScreenEdges, Sprite};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio::time::timeout;
use tokio_native_tls::{TlsConnector, native_tls};
use tokio_tungstenite::client_async_with_config;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::{HeaderValue, uri::Authority};

use super::{Heartbeat, LIBRARY, PATH, Reply, Request, TIMEOUT, limits, read, send};

/// Live status for a desktop using a background connection.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Connection {
    /// Only local wraps are possible.
    #[default]
    Offline,
    /// Waiting for the standalone relay, including after an interruption.
    Connecting,
    /// The number of desktops in this ring, including this one.
    Online(usize),
}

type Wake = Arc<dyn Fn() + Send + Sync>;

/// A loopback socket or an explicit secure WebSocket URL, fixed for the session.
#[derive(Clone)]
pub struct Endpoint {
    address: Authority,
    tls: Option<TlsConnector>,
}

impl FromStr for Endpoint {
    type Err = anyhow::Error;

    fn from_str(value: &str) -> Result<Self> {
        let Some(host) = value.strip_prefix("wss://") else {
            return Self::local(value.parse().context("use a loopback address and port or wss://host/v2")?);
        };
        let address: Authority = host.strip_suffix(PATH).or_else(|| host.strip_suffix('/')).unwrap_or(host).parse()?;
        ensure!(!address.as_str().contains('@'), "relay URLs cannot contain credentials");
        ensure!(address.port_u16().map_or(address.as_str() == address.host(), |port| port != 0), "invalid relay port");
        ensure!(!address.host().is_empty(), "invalid relay host");
        Ok(Self { address, tls: Some(native_tls::TlsConnector::new()?.into()) })
    }
}

impl Endpoint {
    /// Plain WebSockets are confined to a specific port on this computer.
    pub fn local(address: SocketAddr) -> Result<Self> {
        ensure!(address.ip().is_loopback() && address.port() != 0, "use a loopback address and a nonzero port");
        Ok(Self { address: address.to_string().parse()?, tls: None })
    }

    /// Whether the user configured a secure connection to a hosted relay.
    pub fn hosted(&self) -> bool {
        self.tls.is_some()
    }

    #[cfg(test)]
    pub(super) fn trust_test_certificate(&mut self, der: &[u8]) {
        let root = native_tls::Certificate::from_der(der).unwrap();
        self.tls = Some(native_tls::TlsConnector::builder().add_root_certificate(root).build().unwrap().into());
    }

    async fn connect(&self, wake: Option<Wake>) -> Result<Link> {
        timeout(TIMEOUT, async {
            let host = self.address.host().trim_matches(['[', ']']);
            let stream = TcpStream::connect((host, self.address.port_u16().unwrap_or(443))).await?;
            stream.set_nodelay(true)?;
            if let Some(tls) = &self.tls {
                let stream = tls.connect(host, stream).await?;
                Link::join(stream, format!("wss://{}{PATH}", self.address), wake).await
            } else {
                Link::join(stream, format!("ws://{}{PATH}", self.address), wake).await
            }
        })
        .await?
    }
}

struct Link {
    library: bool,
    requests: mpsc::Sender<Request>,
    replies: mpsc::Receiver<Reply>,
    task: JoinHandle<()>,
    online: Option<usize>,
}

impl Link {
    async fn join(stream: impl AsyncRead + AsyncWrite + Unpin + Send + 'static, url: String, wake: Option<Wake>) -> Result<Self> {
        let mut request = url.into_client_request()?;
        request.headers_mut().insert(LIBRARY, HeaderValue::from_static("1"));
        let (mut socket, response) = client_async_with_config(request, stream, Some(limits())).await?;
        let library = response.headers().get(LIBRARY).is_some_and(|value| value == "1");
        ensure!(matches!(read(&mut socket).await?, Reply::Joined), "expected a welcome");

        let (requests, mut transmit) = mpsc::channel(64);
        let (receive, replies) = mpsc::channel(64);
        let task = tokio::spawn(async move {
            let mut heartbeat = Heartbeat::default();
            let mut clock = Heartbeat::clock();
            loop {
                tokio::select! {
                    _ = clock.tick() => {
                        if heartbeat.probe(&mut socket).await.is_err() { break; }
                    }
                    request = transmit.recv() => {
                        let Some(request) = request else { break };
                        if send(&mut socket, &request).await.is_err() { break; }
                    }
                    reply = heartbeat.read(&mut socket) => {
                        let Ok(reply) = reply else { break };
                        if receive.try_send(reply).is_err() { break; }
                        if let Some(wake) = &wake { wake(); }
                    }
                }
            }
        });
        Ok(Self { library, requests, replies, task, online: None })
    }

    fn queue(&self, request: Request) -> Result<()> {
        self.requests.try_send(request).context("relay unavailable or too slow")
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.task.abort();
    }
}

// Dropping the stop sender cancels connection attempts, retry delays and live sockets.
struct Worker {
    ready: mpsc::Receiver<Link>,
    _stop: oneshot::Sender<()>,
    restore_bounce: bool,
}

impl Worker {
    async fn relay(ready: mpsc::Sender<Link>, endpoint: Endpoint, wake: Wake) {
        let mut delay = Duration::from_secs(1);
        loop {
            if let Ok(link) = endpoint.connect(Some(wake.clone())).await {
                let requests = link.requests.clone();
                if ready.send(link).await.is_err() {
                    return;
                }
                wake();
                requests.closed().await;
                wake();
                delay = Duration::from_secs(1);
            }
            tokio::time::sleep(delay).await;
            delay = (delay * 2).min(Duration::from_secs(8));
        }
    }
}

/// A desktop on the relay. Call [Client::advance] and [Client::poll] at the local frame rate.
pub struct Client {
    /// Local simulation and input.
    pub scene: Scene,
    cast: HashMap<Original, Sprite>,
    link: Option<Link>,
    worker: Option<Worker>,
}

impl Client {
    /// Start offline. Only an incoming visitor needs the local copy of its artwork.
    pub fn new(scene: Scene) -> Self {
        Self { scene, cast: HashMap::new(), link: None, worker: None }
    }

    /// Join a local relay by its listening address.
    pub async fn connect(&mut self, address: SocketAddr) -> Result<()> {
        self.connect_to(&Endpoint::local(address)?).await
    }

    /// Join the ring on a fresh connection.
    pub async fn connect_to(&mut self, endpoint: &Endpoint) -> Result<()> {
        self.disconnect();
        self.link = Some(endpoint.connect(None).await?);
        Ok(())
    }

    /// Join a relay without blocking the desktop. Wake on a connection,
    /// incoming data or a broken link. Retry until the user disconnects.
    pub fn start_relay(&mut self, endpoint: Endpoint, wake: impl Fn() + Send + Sync + 'static) -> Result<()> {
        ensure!(self.worker.is_none() && self.link.is_none(), "already connected");
        let (send, ready) = mpsc::channel(1);
        let (stop, stopped) = oneshot::channel();
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
        std::thread::Builder::new().name("Sprites network".into()).spawn(move || {
            runtime.block_on(async {
                tokio::select! {
                    _ = stopped => (),
                    _ = Worker::relay(send, endpoint, Arc::new(wake)) => (),
                }
            });
        })?;
        let restore_bounce = self.scene.screen_edges() == ScreenEdges::Bounce;
        if restore_bounce {
            self.scene.set_screen_edges(ScreenEdges::WrapSides);
        }
        self.worker = Some(Worker { ready, _stop: stop, restore_bounce });
        Ok(())
    }

    /// Current selection and availability of the background connection.
    pub fn connection(&self) -> Connection {
        if self.worker.is_some() {
            self.link.as_ref().and_then(|l| l.online).map_or(Connection::Connecting, Connection::Online)
        } else {
            Connection::Offline
        }
    }

    /// An explicit edge choice supersedes the temporary side exits.
    pub fn choose_edges(&mut self, edges: ScreenEdges) {
        if let Some(worker) = &mut self.worker {
            worker.restore_bounce = false;
            if edges == ScreenEdges::Bounce {
                self.disconnect();
            }
        }
        self.scene.set_screen_edges(edges);
    }

    /// A replacement link's wake can arrive while a menu is open and the old
    /// connection still needs draining. Check again before putting the desktop to sleep.
    pub fn connection_pending(&self) -> bool {
        self.link.is_none() && self.worker.as_ref().is_some_and(|w| !w.ready.is_empty())
    }

    /// Leave the ring. Visitors already on this desktop stay here.
    pub fn disconnect(&mut self) {
        self.link = None;
        if self.worker.take().is_some_and(|w| w.restore_bounce) {
            self.scene.set_screen_edges(ScreenEdges::Bounce);
        }
    }

    /// Advance physics and queue each crossing once. No throw waits for a reply.
    pub fn advance(&mut self, now: Duration) -> usize {
        // A background desktop waits for its first count. Direct recording clients don't subscribe.
        let Some(link) = self.link.as_ref().filter(|link| link.online.map_or(self.worker.is_none(), |count| count > 1)) else {
            self.scene.advance_local(now, self.connection() == Connection::Online(1));
            return 0;
        };
        self.scene.send_flights(now, |flight| (link.library || flight.legacy()) && link.requests.try_send(Request::Throw(flight)).is_ok())
    }

    /// Apply available messages without blocking and count the newly arrived characters.
    pub fn poll(&mut self) -> Result<usize> {
        self.poll_with(|_, _| {})
    }

    /// Let a desktop queue a local library lookup when a visitor isn't already loaded.
    pub fn poll_with(&mut self, mut lookup: impl FnMut(Fingerprint, Flight)) -> Result<usize> {
        let result = self.drain(&mut lookup);
        if result.is_err() {
            if self.worker.is_some() && self.link.is_some() {
                self.link = None;
            } else {
                self.disconnect();
            }
        }
        result
    }

    fn drain(&mut self, lookup: &mut impl FnMut(Fingerprint, Flight)) -> Result<usize> {
        if self.link.is_none() {
            let Some(worker) = &mut self.worker else { return Ok(0) };
            let link = match worker.ready.try_recv() {
                Ok(link) => link,
                Err(mpsc::error::TryRecvError::Empty) => return Ok(0),
                Err(_) => bail!("network worker stopped"),
            };
            self.link.insert(link).queue(Request::Watch)?;
        }
        let mut arrivals = 0;
        while let Ok(reply) = self.link.as_mut().unwrap().replies.try_recv() {
            arrivals += self.handle(reply, lookup)?;
        }
        ensure!(!self.link.as_ref().unwrap().replies.is_closed(), "relay disconnected");
        Ok(arrivals)
    }

    /// Wait for a round trip. Useful for deterministic recordings and tests.
    pub async fn sync(&mut self) -> Result<usize> {
        let result = timeout(TIMEOUT, self.exchange()).await.context("relay timed out").and_then(|r| r);
        if result.is_err() {
            self.disconnect();
        }
        result
    }

    async fn exchange(&mut self) -> Result<usize> {
        self.link.as_ref().context("not connected")?.queue(Request::Sync)?;
        let mut arrivals = 0;
        loop {
            let reply = self.link.as_mut().unwrap().replies.recv().await.context("relay disconnected")?;
            if matches!(reply, Reply::Synced) {
                return Ok(arrivals);
            }
            arrivals += self.handle(reply, &mut |_, _| {})?;
        }
    }

    fn handle(&mut self, reply: Reply, lookup: &mut impl FnMut(Fingerprint, Flight)) -> Result<usize> {
        match reply {
            Reply::Joined => bail!("duplicate welcome"),
            Reply::Online { count } => self.link.as_mut().unwrap().online = Some(count),
            Reply::Synced => {}
            Reply::Arrival(flight) => {
                if !self.scene.can_add(1) {
                    return Ok(0);
                }
                if let Some(original) = flight.original() {
                    let art = match self.cast.entry(original) {
                        Entry::Occupied(entry) => entry.into_mut(),
                        Entry::Vacant(entry) => entry.insert(original.load()?),
                    };
                    return Ok(usize::from(self.scene.arrive(flight, art).is_some()));
                }
                if let Some(hash) = flight.fingerprint() {
                    if let Some(art) = self.scene.find_sprite(hash) {
                        return Ok(usize::from(self.scene.arrive(flight, &art).is_some()));
                    }
                    lookup(hash, flight);
                }
            }
        }
        Ok(0)
    }
}
