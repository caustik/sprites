//! Loopback tests use the same sockets, protocol and scenes as the recorder.

use std::net::SocketAddr;
use std::sync::Arc;

use sprites::{Desktop, Gravity, Id, Original, Scene, ScreenEdges, Sprite};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, copy_bidirectional};
use tokio::net::TcpListener;
use tokio::sync::{Notify, oneshot};
use tokio_tungstenite::client_async_with_config;
use tokio_tungstenite::tungstenite::{Error, client::IntoClientRequest};

use super::*;

const STEP: Duration = Duration::from_millis(144);

struct Relay {
    address: SocketAddr,
    task: tokio::task::JoinHandle<Result<()>>,
}

impl Relay {
    async fn start() -> Self {
        Self::delayed(Duration::ZERO).await
    }

    async fn delayed(delay: Duration) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        Self { address: listener.local_addr().unwrap(), task: tokio::spawn(serve_with_delay(listener, delay)) }
    }

    async fn hosted() -> (Self, oneshot::Sender<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (stop, stopped) = oneshot::channel();
        let task = tokio::spawn(serve_hosted(listener, async {
            let _ = stopped.await;
        }));
        (Self { address, task }, stop)
    }

    async fn forwarded(&self, path: &str, headers: &[(&'static str, &str)]) -> Result<Socket, Error> {
        let mut request = format!("ws://{}{path}", self.address).into_client_request()?;
        for &(name, value) in headers {
            request.headers_mut().append(name, value.parse().unwrap());
        }
        let stream = TcpStream::connect(self.address).await?;
        Ok(client_async_with_config(request, stream, Some(limits())).await?.0)
    }

    async fn join(&self) -> Client {
        let mut client = Client::new(scene());
        client.connect(self.address).await.unwrap();
        client
    }

    async fn raw(&self) -> Socket {
        self.upgrade(TcpStream::connect(self.address).await.unwrap()).await
    }

    async fn upgrade(&self, stream: TcpStream) -> Socket {
        let (mut socket, _) = client_async_with_config(format!("ws://{}{PATH}", self.address), stream, Some(limits())).await.unwrap();
        assert!(matches!(read(&mut socket).await.unwrap(), Reply::Joined));
        socket
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn scene() -> Scene {
    let mut scene = Scene::new(Desktop::new([[0, 0, 300, 200]]).unwrap());
    scene.set_screen_edges(ScreenEdges::Wrap);
    scene.set_gravity(Gravity::Off);
    scene
}

fn launch(scene: &mut Scene, sprite: &Sprite, left: bool, now: Duration) -> Id {
    let start = if left { (102, 80) } else { (160, 80) };
    let id = scene.add(sprite, start, None, None);
    let (body, desktop) = scene.input(id).unwrap();
    body.press(start, now);
    body.release((if left { 62 } else { 200 }, 80), desktop, now + Duration::from_millis(40));
    id
}

fn throw(client: &mut Client) -> Id {
    let id = launch(&mut client.scene, &Original::Pip.load().unwrap(), false, Duration::ZERO);
    assert_eq!(client.advance(STEP), 1);
    id
}

fn flight() -> Flight {
    let mut local = scene();
    launch(&mut local, &Original::Pip.load().unwrap(), false, Duration::ZERO);
    let mut flight = None;
    assert_eq!(
        local.send_flights(STEP, |f| {
            flight = Some(f);
            true
        }),
        1
    );
    flight.unwrap()
}

// Move only the test runtime's deadlines. Socket I/O still runs in real time.
async fn elapse(duration: Duration) {
    tokio::time::pause();
    tokio::time::advance(duration).await;
    tokio::time::resume();
    tokio::task::yield_now().await;
}

#[tokio::test]
async fn slow_handshakes_expire_independently_without_blocking_new_desktops() {
    let relay = Relay::start().await;
    let mut a = relay.join().await;
    let mut pending = Vec::new();
    for _ in 0..32 {
        pending.push(TcpStream::connect(relay.address).await.unwrap());
    }
    let mut b = relay.join().await;
    let id = throw(&mut a);
    assert!(a.scene.get(id).is_none());
    assert_eq!(a.sync().await.unwrap(), 0);
    assert_eq!(b.sync().await.unwrap(), 1);
    let _late = relay.upgrade(pending.pop().unwrap()).await;
    elapse(TIMEOUT + Duration::from_millis(50)).await;
    for stream in pending {
        let closed = timeout(Duration::from_secs(1), stream.peek(&mut [0])).await.unwrap();
        assert!(matches!(closed, Ok(0) | Err(_)));
    }
    assert_eq!(a.sync().await.unwrap(), 0);
    assert_eq!(b.sync().await.unwrap(), 0);
}

#[tokio::test]
async fn a_large_ring_connects_its_first_and_last_desktops_in_both_directions() {
    let count = if std::env::var_os("SPRITES_SOAK").is_some() { 1024 } else { 256 };
    let relay = Relay::start().await;
    let mut first = relay.join().await;
    let mut observer = relay.raw().await;
    send(&mut observer, &Request::Watch).await.unwrap();
    let mut peers = Vec::new();
    for _ in 3..count {
        peers.push(relay.raw().await);
    }
    let mut last = relay.join().await;
    timeout(TIMEOUT, async { while !matches!(read(&mut observer).await.unwrap(), Reply::Online { count: n } if n == count) {} })
        .await
        .unwrap();

    let left = launch(&mut first.scene, &Original::Pip.load().unwrap(), true, Duration::ZERO);
    assert_eq!(first.advance(STEP), 1);
    let right = throw(&mut last);
    assert!(first.scene.get(left).is_none());
    assert!(last.scene.get(right).is_none());
    let mut arrivals = first.sync().await.unwrap();
    assert_eq!(last.sync().await.unwrap(), 1);
    arrivals += first.sync().await.unwrap();
    assert_eq!(arrivals, 1);
    assert_eq!(first.scene.frames().count(), 1);
    assert_eq!(last.scene.frames().count(), 1);
}

#[tokio::test]
async fn excess_throws_are_dropped_and_the_next_one_passes_after_refill() {
    let relay = Relay::start().await;
    let mut a = relay.raw().await;
    let mut b = relay.raw().await;
    let flight = flight();
    for _ in 0..17 {
        send(&mut a, &Request::Throw(flight.clone())).await.unwrap();
    }
    send(&mut a, &Request::Sync).await.unwrap();
    assert!(matches!(read(&mut a).await.unwrap(), Reply::Synced));
    send(&mut b, &Request::Sync).await.unwrap();
    for _ in 0..16 {
        assert!(matches!(read(&mut b).await.unwrap(), Reply::Arrival(_)));
    }
    assert!(matches!(read(&mut b).await.unwrap(), Reply::Synced));
    elapse(Duration::from_millis(250)).await;
    send(&mut a, &Request::Throw(flight)).await.unwrap();
    assert!(matches!(timeout(TIMEOUT, read(&mut b)).await.unwrap().unwrap(), Reply::Arrival(_)));
}

#[tokio::test]
async fn a_stale_neighbour_leaves_the_ring_while_idle_desktops_stay_online() {
    let relay = Relay::start().await;
    let mut a = relay.join().await;
    let _silent = relay.raw().await;
    let mut b = relay.join().await;
    for _ in 0..3 {
        elapse(HEARTBEAT + Duration::from_millis(50)).await;
        a.sync().await.unwrap();
        b.sync().await.unwrap();
    }
    let id = throw(&mut a);
    assert!(a.scene.get(id).is_none());
    assert_eq!(a.sync().await.unwrap(), 0);
    assert_eq!(b.sync().await.unwrap(), 1);
    assert_eq!(b.scene.frames().count(), 1);
}

async fn mock_relay() -> (Client, Socket) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut a = Client::new(scene());
    let accept = async {
        let mut socket = tokio_tungstenite::accept_async(listener.accept().await.unwrap().0).await.unwrap();
        send(&mut socket, &Reply::Joined).await.unwrap();
        socket
    };
    let (server, result) = tokio::join!(accept, a.connect(listener.local_addr().unwrap()));
    result.unwrap();
    tokio::task::yield_now().await;
    (a, server)
}

#[tokio::test]
async fn missing_pongs_disconnect_the_client_even_when_the_server_keeps_chatting() {
    let (mut a, mut server) = mock_relay().await;
    elapse(HEARTBEAT + Duration::from_millis(50)).await;
    send(&mut server, &Reply::Online { count: 2 }).await.unwrap();
    // Read the ping but never drive the socket again to flush its automatic pong.
    assert!(matches!(timeout(TIMEOUT, server.next()).await.unwrap(), Some(Ok(Message::Ping(_)))));
    elapse(HEARTBEAT + Duration::from_millis(50)).await;
    timeout(TIMEOUT, async {
        while a.poll().is_ok() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
}

#[test]
fn a_full_local_queue_wraps_the_original_character() {
    let mut local = scene();
    let id = launch(&mut local, &Original::Pip.load().unwrap(), false, Duration::ZERO);
    let mut attempts = 0;
    assert_eq!(
        local.send_flights(STEP, |_| {
            attempts += 1;
            false
        }),
        0
    );
    assert_eq!(attempts, 1);
    assert!(local.stardust(id).is_none());
    local.advance(Duration::from_millis(200));
    assert_eq!(local.get(id).unwrap().position(), (22, 80));
}

#[tokio::test]
async fn the_receiver_adds_a_visitor_without_sending_any_response() {
    let (mut b, mut socket) = mock_relay().await;
    send(&mut socket, &Reply::Arrival(flight())).await.unwrap();
    timeout(TIMEOUT, async {
        while b.poll().unwrap() == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(b.scene.frames().count(), 1);
    // The recorder's explicit barrier must be the first message on this socket.
    let barrier = async {
        assert!(matches!(read(&mut socket).await.unwrap(), Request::Sync));
        send(&mut socket, &Reply::Synced).await.unwrap();
    };
    let (_, arrivals) = tokio::join!(barrier, b.sync());
    assert_eq!(arrivals.unwrap(), 0);
}

#[tokio::test]
async fn a_throw_frees_the_slot_without_waiting_for_any_reply() {
    let (mut a, mut socket) = mock_relay().await;
    a.scene.set_sprite_limit(1);
    let id = throw(&mut a);
    assert!(a.scene.get(id).is_none());
    assert!(a.scene.can_add(1));
    assert!(matches!(timeout(TIMEOUT, read(&mut socket)).await.unwrap().unwrap(), Request::Throw(_)));
    elapse(TIMEOUT * 3).await;
    assert_eq!(a.poll().unwrap(), 0);
    a.disconnect();
    assert_eq!(a.scene.frames().count(), 0);
}

#[tokio::test]
async fn a_flight_needs_no_receiver_reply_and_is_never_replayed() {
    let relay = Relay::start().await;
    let mut a = relay.join().await;
    let mut b = relay.raw().await;
    let mut c = relay.join().await;
    let id = throw(&mut a);
    let Reply::Arrival(flight) = timeout(TIMEOUT, read(&mut b)).await.unwrap().unwrap() else { panic!() };
    assert_eq!(flight.original(), Some(Original::Pip));
    drop(b);
    assert_eq!(a.sync().await.unwrap(), 0);
    assert!(a.scene.get(id).is_none());
    assert_eq!(c.sync().await.unwrap(), 0);
    let mut rejoined = relay.join().await;
    assert_eq!(rejoined.sync().await.unwrap(), 0);
}

fn desktop(address: SocketAddr, wake: &Arc<Notify>) -> Client {
    let mut client = Client::new(scene());
    let wake = wake.clone();
    client.start_relay(Endpoint::local(address).unwrap(), move || wake.notify_one()).unwrap();
    client
}

// No frame timer. An empty desktop must get a wake for a visitor.
async fn wait_for(wake: &Notify, mut done: impl FnMut() -> bool) {
    timeout(TIMEOUT, async {
        loop {
            wake.notified().await;
            if done() {
                return;
            }
        }
    })
    .await
    .expect("missing desktop wake");
}

#[tokio::test]
async fn background_desktops_wake_for_neighbours_and_the_return_of_the_last_sprite() {
    let relay = Relay::start().await;
    let wake = Arc::new(Notify::new());
    let mut a = desktop(relay.address, &wake);
    wait_for(&wake, || {
        a.poll().unwrap();
        a.connection() == Connection::Online(1)
    })
    .await;
    let mut b = desktop(relay.address, &wake);
    wait_for(&wake, || {
        a.poll().unwrap();
        b.poll().unwrap();
        [a.connection(), b.connection()] == [Connection::Online(2); 2]
    })
    .await;

    let first = throw(&mut a);
    a.poll().unwrap();
    wait_for(&wake, || {
        a.poll().unwrap();
        b.poll().unwrap();
        b.scene.frames().count() == 1
    })
    .await;
    assert_eq!(a.scene.frames().count(), 0);
    assert!(!a.connection_pending());
    // Wait for Pip to clear the edge before grabbing him for the return throw.
    assert_eq!(b.advance(Duration::from_millis(96)), 0);
    let (visitor, (x, y), _) = b.scene.frames().next().unwrap();
    let (body, desktop) = b.scene.input(visitor).unwrap();
    body.press((x, y), Duration::from_millis(96));
    body.release((x - 40, y), desktop, Duration::from_millis(136));
    assert_eq!(b.advance(Duration::from_millis(240)), 1);
    b.poll().unwrap();
    wait_for(&wake, || {
        a.poll().unwrap();
        b.poll().unwrap();
        a.scene.frames().count() == 1
    })
    .await;
    assert!(a.scene.get(first).is_none());
    assert_eq!(b.scene.frames().count(), 0);
    b.disconnect();
    wait_for(&wake, || {
        a.poll().unwrap();
        a.connection() == Connection::Online(1)
    })
    .await;
    assert_eq!(b.connection(), Connection::Offline);
}

#[tokio::test]
async fn default_desktops_can_drop_pip_through_the_taskbar_and_throw_him_back_up() {
    let relay = Relay::start().await;
    let wake = Arc::new(Notify::new());
    let mut clients = Vec::new();
    let ms = Duration::from_millis;
    for count in 1..=5 {
        let mut client = Client::new(Scene::new(Desktop::from_displays([([0, 0, 300, 248], 200)]).unwrap()));
        let signal = wake.clone();
        client.start_relay(Endpoint::local(relay.address).unwrap(), move || signal.notify_one()).unwrap();
        clients.push(client);
        // Join in order, as the original client did. Leave gravity and edges at their defaults.
        wait_for(&wake, || {
            for client in &mut clients {
                client.poll().unwrap();
            }
            clients.iter().all(|c| c.connection() == Connection::Online(count))
        })
        .await;
        if count != 2 && count != 5 {
            continue;
        }
        let below = if count == 2 { 1 } else { 3 };
        let start = ms(count as u64 * 1000);
        for client in &mut clients {
            client.advance(start);
        }
        let home = &mut clients[0];
        let id = home.scene.add(&Original::Pip.load().unwrap(), (80, 167), None, None);
        let (body, desktop) = home.scene.input(id).unwrap();
        body.press((98, 182), start);
        body.drag((98, 220), desktop, start + ms(64));
        body.release((98, 220), desktop, start + ms(200));
        assert_eq!(home.advance(start + ms(320)), 0);
        assert!((205..248).contains(&home.scene.get(id).unwrap().position().1));
        assert_eq!(home.advance(start + ms(416)), 1);
        assert!(home.scene.get(id).is_none());
        home.sync().await.unwrap();

        let lower = &mut clients[below];
        lower.advance(start + ms(416));
        assert_eq!(lower.sync().await.unwrap(), 1);
        let (visitor, (x, y), _) = lower.scene.frames().next().unwrap();
        assert!(y < 0 && lower.scene.stardust(visitor).is_some());
        assert_eq!(lower.advance(start + ms(592)), 0);
        let (body, desktop) = lower.scene.input(visitor).unwrap();
        let y = body.position().1;
        assert!(y > 0);
        body.press((x, y), start + ms(592));
        body.release((x, 0), desktop, start + ms(632));
        assert_eq!(lower.advance(start + ms(688)), 1);
        lower.sync().await.unwrap();
        let home = &mut clients[0];
        home.advance(start + ms(688));
        assert_eq!(home.sync().await.unwrap(), 1);
        let (returned, (_, y), _) = home.scene.frames().next().unwrap();
        assert!(y > 200 && home.scene.stardust(returned).is_some());
        assert_eq!(home.advance(start + ms(752)), 0);
        assert!(home.scene.get(returned).unwrap().position().1 < 167);
        home.scene.remove(returned);
    }
}

#[tokio::test]
async fn a_solo_wrap_has_stardust_and_keeps_the_same_sprite_until_a_neighbour_joins() {
    let relay = Relay::start().await;
    let wake = Arc::new(Notify::new());
    let mut a = desktop(relay.address, &wake);
    wait_for(&wake, || {
        a.poll().unwrap();
        a.connection() == Connection::Online(1)
    })
    .await;
    a.scene.set_sprite_limit(1);
    let id = launch(&mut a.scene, &Original::Pip.load().unwrap(), false, Duration::ZERO);
    assert_eq!(a.advance(STEP), 0);
    assert!(a.scene.stardust(id).is_some());
    assert_eq!(a.scene.frames().count(), 1);

    let mut b = relay.join().await;
    wait_for(&wake, || {
        a.poll().unwrap();
        a.connection() == Connection::Online(2)
    })
    .await;
    assert_eq!(a.advance(Duration::from_millis(350)), 0);
    assert_eq!(a.advance(Duration::from_millis(500)), 1);
    assert!(a.scene.get(id).is_none());
    assert_eq!(a.sync().await.unwrap(), 0);
    assert_eq!(b.sync().await.unwrap(), 1);
    let visitor = b.scene.frames().next().unwrap().0;
    assert!(b.scene.stardust(visitor).is_some());
}

#[tokio::test]
async fn a_desktop_wraps_locally_until_the_relay_becomes_available() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let wake = Arc::new(Notify::new());
    let mut a = desktop(address, &wake);

    // Refuse the first handshake without giving up the port between attempts.
    let (first, _) = timeout(TIMEOUT, listener.accept()).await.unwrap().unwrap();
    drop(first);
    assert_eq!(a.connection(), Connection::Connecting);
    let pip = launch(&mut a.scene, &Original::Pip.load().unwrap(), false, Duration::ZERO);
    assert_eq!(a.advance(STEP), 0);
    assert!(a.scene.get(pip).unwrap().position().0 < 0);
    assert!(a.scene.stardust(pip).is_none());

    let relay = Relay { address, task: tokio::spawn(serve(listener)) };
    let mut b = relay.join().await;
    wait_for(&wake, || {
        a.poll().unwrap();
        a.connection() == Connection::Online(2)
    })
    .await;
    assert_eq!(b.sync().await.unwrap(), 0);
    throw(&mut b);
    wait_for(&wake, || a.poll().unwrap() == 1).await;
    assert_eq!(a.scene.frames().count(), 2);
}

#[tokio::test]
async fn a_background_relay_reconnects_without_replaying_a_throw() {
    let relay = Relay::start().await;
    let wake = Arc::new(Notify::new());
    let _other = relay.join().await;
    let mut a = desktop(relay.address, &wake);
    wait_for(&wake, || {
        a.poll().unwrap();
        a.connection() == Connection::Online(2)
    })
    .await;
    let id = throw(&mut a);
    a.poll().unwrap();
    relay.task.abort();
    wait_for(&wake, || a.poll().is_err()).await;
    assert_eq!(a.connection(), Connection::Connecting);
    assert!(a.scene.get(id).is_none());
    let listener = TcpListener::bind(relay.address).await.unwrap();
    let _restart = Relay { address: relay.address, task: tokio::spawn(serve(listener)) };
    wait_for(&wake, || {
        assert_eq!(a.poll().unwrap(), 0);
        a.connection() == Connection::Online(1)
    })
    .await;
    assert_eq!(a.scene.frames().count(), 0);
    let next = launch(&mut a.scene, &Original::Pip.load().unwrap(), false, STEP);
    assert_eq!(a.advance(STEP * 2), 0);
    assert!(a.scene.get(next).unwrap().position().0 < 0);
    assert!(a.scene.stardust(next).is_some());
    a.choose_edges(ScreenEdges::Bounce);
    assert_eq!(a.connection(), Connection::Offline);
}

#[test]
fn only_a_specific_loopback_port_can_use_plain_websockets() {
    for address in ["0.0.0.0:7171", "192.0.2.1:7171", "127.0.0.1:0", "localhost:7171", "ws://example.org/v2", "ws://127.0.0.1:7171/v2"] {
        assert!(address.parse::<Endpoint>().is_err(), "{address}");
    }
    assert!(!"[::1]:7171".parse::<Endpoint>().unwrap().hosted());
}

#[test]
fn hosted_addresses_accept_only_the_relay_protocol() {
    for address in ["wss://relay.example", "wss://relay.example:443/v2", "wss://[::1]:7171/"] {
        assert!(address.parse::<Endpoint>().unwrap().hosted());
    }
    for address in [
        "https://relay.example",
        "wss://",
        "wss://:443",
        "wss://relay.example:0",
        "wss://relay.example:65536",
        "wss://relay.example:abc",
        "wss://name@relay.example",
        "wss://relay.example/other",
        "wss://relay.example/v1",
        "wss://relay.example/v2?room=1",
        "wss://relay.example/#fragment",
    ] {
        assert!(address.parse::<Endpoint>().is_err(), "{address}");
    }
}

#[tokio::test]
async fn the_visitor_keeps_moving_after_the_sender_disconnects() {
    for left in [false, true] {
        let relay = Relay::start().await;
        let mut a = relay.join().await;
        let mut b = relay.join().await;
        a.scene.set_sprite_limit(1);
        b.scene.set_sprite_limit(1);
        let id = launch(&mut a.scene, &Original::Pip.load().unwrap(), left, Duration::ZERO);
        assert_eq!(a.advance(STEP), 1);
        assert!(a.scene.can_add(1));
        assert!(a.scene.get(id).is_none());
        assert_eq!(a.sync().await.unwrap(), 0);
        assert_eq!(b.sync().await.unwrap(), 1);
        a.disconnect();
        assert!(!b.scene.can_add(1));
        let (visitor, (x, _), _) = b.scene.frames().next().unwrap();
        assert_eq!(x < 0, !left);
        b.advance(Duration::from_millis(72));
        assert_eq!(b.scene.get(visitor).unwrap().position().0 < x, left);
    }
}

#[tokio::test]
async fn leaving_the_ring_restores_bounce_unless_the_user_chose_another_edge_setting() {
    let relay = Relay::start().await;
    let endpoint = Endpoint::local(relay.address).unwrap();
    let mut client = Client::new(scene());
    client.scene.set_screen_edges(ScreenEdges::Bounce);
    client.start_relay(endpoint.clone(), || {}).unwrap();
    assert_eq!(client.scene.screen_edges(), ScreenEdges::WrapSides);
    client.disconnect();
    assert_eq!(client.scene.screen_edges(), ScreenEdges::Bounce);
    client.start_relay(endpoint, || {}).unwrap();
    client.choose_edges(ScreenEdges::Wrap);
    client.disconnect();
    assert_eq!(client.scene.screen_edges(), ScreenEdges::Wrap);
}

#[tokio::test]
async fn four_arrivals_use_the_receivers_current_layout_and_limit() {
    let relay = Relay::start().await;
    let mut client = relay.join().await;
    let mut receiver = relay.join().await;
    receiver.scene.set_sprite_limit(4);
    for (art, from, to) in [
        (Original::Glint, (70, 80), (20, 80)),
        (Original::Pip, (190, 90), (240, 90)),
        (Original::Wisp, (120, 80), (120, 30)),
        (Original::Pip, (160, 85), (160, 135)),
    ] {
        let id = client.scene.add(&art.load().unwrap(), from, None, None);
        let (body, desktop) = client.scene.input(id).unwrap();
        body.press(from, Duration::ZERO);
        body.release(to, desktop, Duration::from_millis(40));
    }
    assert_eq!(client.advance(STEP), 4);
    assert_eq!(client.sync().await.unwrap(), 0);
    assert_eq!(receiver.sync().await.unwrap(), 4);
    assert!(!receiver.scene.can_add(1));
    assert_eq!(client.scene.frames().count(), 0);
    let mut sides = [false; 4];
    assert_eq!(receiver.scene.frames().count(), 4);
    for (_, (x, y), _) in receiver.scene.frames() {
        sides[0] |= x < 0;
        sides[1] |= x > 270;
        sides[2] |= y < 0;
        sides[3] |= y > 180;
    }
    assert_eq!(sides, [true; 4]);
}

#[tokio::test]
async fn a_new_desktop_inherits_motion_and_animation_on_its_own_clock() {
    let relay = Relay::start().await;
    let mut a = relay.join().await;
    let mut b = relay.join().await;
    let id = throw(&mut a);
    assert_eq!(a.sync().await.unwrap(), 0);
    assert_eq!(b.scene.frames().count(), 0);
    assert_eq!(b.sync().await.unwrap(), 1);
    assert!(a.scene.get(id).is_none());

    let mut local = scene();
    launch(&mut local, &Original::Pip.load().unwrap(), false, Duration::ZERO);
    for step in 0..20 {
        let elapsed = Duration::from_millis(step * 8);
        b.advance(elapsed);
        local.advance(STEP + elapsed);
        let (_, position, sample) = b.scene.frames().next().unwrap();
        let (_, expected, reference) = local.frames().next().unwrap();
        assert_eq!(position, expected);
        assert!(sample.image == reference.image);
    }
}

#[tokio::test]
async fn opposite_throws_meet_only_the_receiving_scenery() {
    let relay = Relay::start().await;
    let mut a = relay.join().await;
    let mut b = relay.join().await;
    throw(&mut a);
    launch(&mut b.scene, &Original::Pip.load().unwrap(), true, Duration::ZERO);
    b.advance(STEP);
    let mut arrivals = a.sync().await.unwrap();
    assert_eq!(b.sync().await.unwrap(), 1);
    arrivals += a.sync().await.unwrap();
    assert_eq!(arrivals, 1);
    a.advance(Duration::from_millis(200));
    b.advance(Duration::from_millis(200));
    assert_eq!(a.scene.frames().next().unwrap().1, (240, 80));
    assert_eq!(b.scene.frames().next().unwrap().1, (22, 80));
}

#[tokio::test]
async fn the_last_desktop_gets_its_own_flight_if_the_count_is_stale() {
    let relay = Relay::start().await;
    let mut a = relay.join().await;
    throw(&mut a);
    assert_eq!(a.sync().await.unwrap(), 1);
    a.advance(Duration::from_millis(200));
    assert_eq!(a.scene.frames().next().unwrap().1, (22, 80));
}

#[tokio::test]
async fn only_the_receiver_decides_whether_to_admit_an_arrival() {
    for closed in [true, false] {
        let relay = Relay::start().await;
        let mut a = relay.join().await;
        let mut b = relay.join().await;
        let id = throw(&mut a);
        assert_eq!(a.sync().await.unwrap(), 0);
        if closed {
            b.scene.set_screen_edges(ScreenEdges::Bounce);
        } else {
            b.scene.set_sprite_limit(1);
            b.scene.add(&Original::Wisp.load().unwrap(), (20, 55), None, None);
        }
        assert_eq!(b.sync().await.unwrap(), 0);
        assert_eq!(a.sync().await.unwrap(), 0);
        assert!(a.scene.get(id).is_none());
        assert_eq!(b.scene.frames().count(), usize::from(!closed));
    }
}

#[tokio::test]
async fn every_bundled_character_crosses_both_ways() {
    for &original in Original::ALL {
        let relay = Relay::start().await;
        let mut a = relay.join().await;
        let mut b = relay.join().await;
        let art = original.load().unwrap();
        for left in [false, true] {
            let (sender, receiver) = if left { (&mut b, &mut a) } else { (&mut a, &mut b) };
            let id = launch(&mut sender.scene, &art, left, Duration::ZERO);
            // The whole canvas must clear the left edge, including wide characters.
            assert_eq!(sender.advance(Duration::from_millis(240)), 1, "{original:?}, left={left}");
            assert!(sender.scene.get(id).is_none());
            assert_eq!(sender.sync().await.unwrap(), 0);
            assert_eq!(receiver.sync().await.unwrap(), 1, "{original:?}");
            let (visitor, (x, _), _) = receiver.scene.frames().next().unwrap();
            assert_eq!(receiver.scene.get(visitor).unwrap().sprite().source(), art.source());
            assert_eq!(x < 0, !left, "{original:?}");
            assert!(receiver.scene.stardust(visitor).is_some());
            receiver.scene.remove(visitor);
        }
    }
}

#[tokio::test]
async fn a_matching_local_pack_uses_the_receivers_copy() {
    let relay = Relay::start().await;
    let mut a = relay.join().await;
    let mut b = relay.join().await;
    let file = std::path::Path::new("../examples/friends/Sir Button.spr");
    let local = Sprite::load_from_collection(file, "Sender").unwrap();
    let other = Sprite::load_from_collection(file, "Receiver").unwrap();
    let resident = b.scene.add(&other, (130, 15), None, None);
    launch(&mut a.scene, &local, false, Duration::ZERO);
    assert_eq!(a.advance(STEP), 1);
    assert_eq!(a.sync().await.unwrap(), 0);
    assert_eq!(b.sync().await.unwrap(), 1);
    assert_eq!(b.scene.frames().count(), 2);
    for (id, _, _) in b.scene.frames() {
        assert_eq!(b.scene.get(id).unwrap().sprite().collection(), Some("Receiver"));
        assert_eq!(b.scene.stardust(id).is_some(), id != resident);
    }
}

#[tokio::test]
async fn a_custom_throw_discloses_only_a_fingerprint_and_motion() {
    let relay = Relay::start().await;
    let mut a = relay.join().await;
    let mut b = relay.join().await;
    let local = Sprite::load("../examples/friends/Sir Button.spr").unwrap();
    launch(&mut a.scene, &local, false, Duration::ZERO);
    assert_eq!(a.advance(STEP), 1);
    let incoming = timeout(TIMEOUT, async {
        loop {
            let mut pending = None;
            b.poll_with(|hash, flight| {
                assert_eq!(Some(hash), local.fingerprint());
                pending = Some(flight);
            })
            .unwrap();
            if let Some(flight) = pending {
                break flight;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let wire = serde_json::to_string(&incoming).unwrap();
    assert!(!wire.contains("Sir Button") && !wire.contains("examples") && !wire.contains(".spr"));
    assert!(wire.len() < 512);
    assert!(incoming.original().is_none());
    assert!(b.scene.arrive(incoming.clone(), &Original::SirButton.load().unwrap()).is_none());
    assert!(b.scene.arrive(incoming, &Sprite::load("../examples/pip.spr").unwrap()).is_none());
    assert_eq!(b.sync().await.unwrap(), 0);
    assert_eq!(b.scene.frames().count(), 0);
}

#[tokio::test]
async fn an_older_relay_keeps_new_characters_at_home() {
    let (mut client, mut server) = mock_relay().await;
    let id = launch(&mut client.scene, &Original::Moss.load().unwrap(), false, Duration::ZERO);
    assert_eq!(client.advance(STEP), 0);
    assert!(client.scene.get(id).is_some());
    client.scene = scene();
    throw(&mut client);
    let Request::Throw(flight) = read(&mut server).await.unwrap() else { panic!() };
    assert_eq!(serde_json::to_value(flight).unwrap()["original"], "Pip");
}

#[tokio::test]
async fn a_legacy_neighbour_receives_only_the_original_three_without_leaving_the_ring() {
    let relay = Relay::start().await;
    let mut a = relay.join().await;
    let mut old = relay.raw().await;
    for original in [Original::Tumble, Original::Pip, Original::Glint, Original::Wisp] {
        a.scene = scene();
        launch(&mut a.scene, &original.load().unwrap(), false, Duration::ZERO);
        assert_eq!(a.advance(STEP), 1);
    }
    assert_eq!(a.sync().await.unwrap(), 0);
    send(&mut old, &Request::Sync).await.unwrap();
    for name in ["Pip", "Glint", "Wisp"] {
        let reply: serde_json::Value = read(&mut old).await.unwrap();
        assert_eq!(reply["Arrival"]["original"], name);
    }
    assert!(matches!(read(&mut old).await.unwrap(), Reply::Synced));
    send(&mut old, &Request::Throw(flight())).await.unwrap();
    send(&mut old, &Request::Sync).await.unwrap();
    assert!(matches!(read(&mut old).await.unwrap(), Reply::Synced));
    assert_eq!(a.sync().await.unwrap(), 1);
}

#[tokio::test]
async fn future_names_cross_the_relay_and_unknown_arrivals_do_not_break_the_link() {
    let relay = Relay::start().await;
    let mut a = relay.forwarded(PATH, &[(LIBRARY, "1")]).await.unwrap();
    assert!(matches!(read(&mut a).await.unwrap(), Reply::Joined));
    let mut future = serde_json::to_value(Request::Throw(flight())).unwrap();
    future["Throw"]["original"] = "New Friend".into();
    // Alone, the ring routes back to the same socket. Observe the name intact.
    send(&mut a, &future).await.unwrap();
    let reply: serde_json::Value = timeout(TIMEOUT, read(&mut a)).await.unwrap().unwrap();
    assert_eq!(reply["Arrival"]["original"], "New Friend");
    let mut b = relay.join().await;
    send(&mut a, &future).await.unwrap();
    send(&mut a, &Request::Throw(flight())).await.unwrap();
    send(&mut a, &Request::Sync).await.unwrap();
    assert!(matches!(read(&mut a).await.unwrap(), Reply::Synced));
    assert_eq!(b.sync().await.unwrap(), 1);
    assert_eq!(b.scene.frames().count(), 1);
}

#[tokio::test]
async fn a_failed_link_does_not_recall_sent_characters_and_play_continues_offline() {
    let relay = Relay::start().await;
    let mut a = relay.join().await;
    let _b = relay.join().await;
    let id = throw(&mut a);
    assert_eq!(a.sync().await.unwrap(), 0);
    relay.task.abort();
    assert!(a.sync().await.is_err());
    assert!(a.scene.get(id).is_none());
    let next = launch(&mut a.scene, &Original::Pip.load().unwrap(), false, STEP);
    assert_eq!(a.advance(STEP * 2), 0);
    assert!(a.scene.get(next).unwrap().position().0 < 0);
    assert_eq!(a.poll().unwrap(), 0);
    assert!(a.sync().await.is_err());
}

#[tokio::test]
async fn the_local_relay_rejects_browser_origins_and_unknown_protocols() {
    let relay = Relay::start().await;
    for (path, headers) in [("/other", &[][..]), ("/v1", &[][..]), (PATH, &[("origin", "http://localhost")][..])] {
        let error = relay.forwarded(path, headers).await.unwrap_err();
        assert!(matches!(error, Error::Http(response) if response.status() == 403));
    }
    assert_eq!(relay.join().await.sync().await.unwrap(), 0);
}

const HTTPS: (&str, &str) = ("x-forwarded-proto", "https");

// Stand in for the router on loopback. Its disposable certificate is trusted
// only by the two clients in this test. No system certificate store is changed.
#[tokio::test]
async fn secure_desktops_check_the_certificate_and_hostname_before_exchanging_tumble() {
    use tokio_rustls::TlsAcceptor;
    use tokio_rustls::rustls::{ServerConfig, crypto::ring, pki_types::PrivatePkcs8KeyDer};

    let (relay, _stop) = Relay::hosted().await;
    let backend = relay.address;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let pair = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
    let certificate = pair.cert.der().clone();
    let key = PrivatePkcs8KeyDer::from(pair.signing_key.serialize_der());
    #[allow(deprecated, reason = "The loopback test router uses the same provider as rcgen")]
    let provider = ring::default_provider();
    let config = ServerConfig::builder_with_provider(provider.into())
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![certificate.clone()], key.into())
        .unwrap();
    let acceptor = TlsAcceptor::from(Arc::new(config));
    let router = tokio::spawn(async move {
        let mut connections = tokio::task::JoinSet::new();
        for _ in 0..4 {
            let (stream, _) = listener.accept().await.unwrap();
            let acceptor = acceptor.clone();
            connections.spawn(async move {
                let Ok(stream) = acceptor.accept(stream).await else { return };
                let mut client = BufReader::new(stream);
                let mut line = String::new();
                if client.read_line(&mut line).await.unwrap_or_default() == 0 {
                    return;
                }
                assert_eq!(line, "GET /v2 HTTP/1.1\r\n");
                let mut upstream = TcpStream::connect(backend).await.unwrap();
                upstream.write_all(b"GET /v2 HTTP/1.1\r\nX-Forwarded-Proto: https\r\n").await.unwrap();
                let _ = copy_bidirectional(&mut client, &mut upstream).await;
            });
        }
        connections.join_all().await;
    });

    let mut a = Client::new(scene());
    let mut b = Client::new(scene());
    let mut endpoint: Endpoint = format!("wss://localhost:{port}/v2").parse().unwrap();
    assert!(a.connect_to(&endpoint).await.unwrap_err().is::<tokio_native_tls::native_tls::Error>());
    let mut wrong_host: Endpoint = format!("wss://127.0.0.1:{port}/v2").parse().unwrap();
    wrong_host.trust_test_certificate(&certificate);
    assert!(a.connect_to(&wrong_host).await.unwrap_err().is::<tokio_native_tls::native_tls::Error>());
    endpoint.trust_test_certificate(&certificate);
    a.connect_to(&endpoint).await.unwrap();
    b.connect_to(&endpoint).await.unwrap();
    let id = launch(&mut a.scene, &Original::Tumble.load().unwrap(), false, Duration::ZERO);
    assert_eq!(a.advance(STEP), 1);
    assert!(a.scene.get(id).is_none());
    assert_eq!(a.sync().await.unwrap(), 0);
    assert_eq!(b.sync().await.unwrap(), 1);
    assert_eq!(b.scene.frames().count(), 1);
    a.disconnect();
    b.disconnect();
    timeout(TIMEOUT, router).await.unwrap().unwrap();
}

#[tokio::test]
async fn health_checks_and_rejected_upgrades_never_enter_the_hosted_ring() {
    let (relay, _stop) = Relay::hosted().await;
    let mut probe = TcpStream::connect(relay.address).await.unwrap();
    probe.write_all(b"GET /health HTTP/1.1\r\nHost: relay\r\n").await.unwrap();
    probe.write_all(b"\r\n").await.unwrap();
    let mut response = String::new();
    timeout(TIMEOUT, probe.read_to_string(&mut response)).await.unwrap().unwrap();
    assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
    for (path, headers) in [
        (PATH, &[][..]),
        (PATH, &[("x-forwarded-proto", "http")][..]),
        (PATH, &[HTTPS, HTTPS][..]),
        (PATH, &[(HTTPS.0, "https, http")][..]),
        (PATH, &[HTTPS, ("origin", "https://example.org")][..]),
        ("/health", &[HTTPS][..]),
        ("/v1", &[HTTPS][..]),
        ("/v2?room=1", &[HTTPS][..]),
    ] {
        let error = relay.forwarded(path, headers).await.unwrap_err();
        assert!(matches!(error, Error::Http(response) if response.status() == 403));
    }
    let mut a = relay.forwarded(PATH, &[HTTPS]).await.unwrap();
    assert!(matches!(read(&mut a).await.unwrap(), Reply::Joined));
    send(&mut a, &Request::Watch).await.unwrap();
    assert!(matches!(timeout(TIMEOUT, read(&mut a)).await.unwrap().unwrap(), Reply::Online { count: 1 }));
}

#[tokio::test]
async fn hosted_shutdown_drains_queued_visitors_before_closing_the_sockets() {
    let (mut relay, stop) = Relay::hosted().await;
    let mut a = relay.forwarded(PATH, &[HTTPS]).await.unwrap();
    let mut b = relay.forwarded(PATH, &[HTTPS]).await.unwrap();
    assert!(matches!(read(&mut a).await.unwrap(), Reply::Joined));
    assert!(matches!(read(&mut b).await.unwrap(), Reply::Joined));
    send(&mut a, &Request::Throw(flight())).await.unwrap();
    send(&mut a, &Request::Sync).await.unwrap();
    assert!(matches!(read(&mut a).await.unwrap(), Reply::Synced));
    stop.send(()).unwrap();
    timeout(TIMEOUT, &mut relay.task).await.unwrap().unwrap().unwrap();
    assert!(matches!(read(&mut b).await.unwrap(), Reply::Arrival(_)));
    for mut socket in [a, b] {
        assert!(matches!(socket.next().await, Some(Ok(Message::Close(_)))));
    }
    assert!(TcpStream::connect(relay.address).await.is_err());
}

#[tokio::test]
async fn unexpected_fields_and_oversized_messages_disconnect_only_the_sender() {
    let relay = Relay::start().await;
    let mut a = relay.join().await;
    let message = serde_json::to_value(Request::Throw(flight())).unwrap();
    for (key, value) in
        [("path", serde_json::json!("file.spr")), ("velocity", serde_json::json!([100000, 0])), ("original", serde_json::json!("custom"))]
    {
        let mut bad = message.clone();
        bad["Throw"][key] = value;
        let mut socket = relay.raw().await;
        send(&mut socket, &bad).await.unwrap();
        assert!(timeout(TIMEOUT, read::<Reply>(&mut socket)).await.unwrap().is_err());
    }
    let mut socket = relay.raw().await;
    send(&mut socket, &"x".repeat(2048)).await.unwrap();
    assert!(timeout(TIMEOUT, read::<Reply>(&mut socket)).await.unwrap().is_err());
    assert_eq!(a.sync().await.unwrap(), 0);
    assert_eq!(a.scene.frames().count(), 0);
}

#[tokio::test]
async fn independent_clocks_keep_running_during_a_delayed_handoff() {
    let delay = Duration::from_millis(30);
    let relay = Relay::delayed(delay).await;
    let mut a = relay.join().await;
    let mut b = relay.join().await;
    let id = throw(&mut a);
    let resident = a.scene.add(&Original::Pip.load().unwrap(), (20, 150), None, None);
    let (body, desktop) = a.scene.input(resident).unwrap();
    body.press((20, 150), STEP - Duration::from_millis(40));
    body.release((26, 150), desktop, STEP);
    let start = tokio::time::Instant::now();
    assert_eq!(a.poll().unwrap(), 0);
    let mut fast = tokio::time::interval(Duration::from_millis(8));
    let mut slow = tokio::time::interval(Duration::from_millis(33));
    let mut received = 0;
    timeout(TIMEOUT, async {
        while received == 0 {
            tokio::select! {
                _ = fast.tick() => {
                    a.advance(STEP + start.elapsed());
                    assert_eq!(a.poll().unwrap(), 0);
                }
                _ = slow.tick() => {
                    b.advance(Duration::from_secs(3600) + start.elapsed());
                    received += b.poll().unwrap();
                }
            }
        }
    })
    .await
    .unwrap();
    assert!(start.elapsed() >= delay);
    assert!(a.scene.get(id).is_none());
    assert_eq!(received, 1);
    assert!(a.scene.get(resident).unwrap().position().0 > 26);
    assert_eq!(b.scene.frames().count(), 1);
}
