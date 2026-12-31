//! Record the five-desktop showcase with one process per desktop.
//! The pipes carry recording commands, delivery measurements and rendered pixels.
//! Characters only travel through the WebSocket relay.

mod canvas;
mod network;

use std::env;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::SocketAddr;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail, ensure};
use image::RgbaImage;
use sprites::Scene;
use sprites_relay::{Client, Endpoint};

use canvas::Canvas;
use network::{FRAMES, H, Screen, Snapshot, W};

#[tokio::main(flavor = "current_thread")]
async fn desktop(index: usize, endpoint: Endpoint) -> Result<()> {
    let mut client = Client::new(Scene::new(network::desktop(index)?));
    let screen = Screen::new(index, &mut client.scene)?;
    client.connect_to(&endpoint).await?;
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    output.write_all(b"+")?;
    output.flush()?;
    let mut time = Duration::ZERO;
    let mut step = 0;
    let mut command = [0];
    while input.read(&mut command)? != 0 {
        match command[0] {
            b'R' => {
                drop(output);
                return realtime(index, client, screen).await;
            }
            b'T' => {
                time += Duration::from_millis(8);
                output.write_all(&[client.advance(time) as u8])?;
            }
            b'S' => output.write_all(&[client.sync().await? as u8])?,
            b'F' => {
                if let Some(panel) = screen.frame(&mut client.scene, step, false) {
                    output.write_all(panel.0.as_raw())?;
                } else {
                    output.write_all(b"+")?;
                }
                step += 1;
            }
            _ => bail!("unknown recorder command"),
        }
        output.flush()?;
    }
    Ok(())
}

// After a single start signal each process owns its clock. A slow GIF encoder
// must never block a desktop's physics or its WebSocket task.
async fn realtime(index: usize, mut client: Client, screen: Screen) -> Result<()> {
    let (tx, rx) = std::sync::mpsc::channel::<([u8; 10], Canvas)>();
    let writer = std::thread::spawn(move || -> io::Result<()> {
        let mut out = io::stdout().lock();
        for (header, pixels) in rx {
            out.write_all(&header)?;
            out.write_all(pixels.0.as_raw())?;
            out.flush()?;
        }
        Ok(())
    });
    let mut clock = tokio::time::interval(Duration::from_millis([8, 17, 22, 26, 31][index]));
    clock.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let start = Instant::now();
    let mut header = [0u8; 10];
    let mut frame = 0;
    while frame < FRAMES {
        clock.tick().await;
        let elapsed = start.elapsed();
        let departure = SystemTime::now();
        let sent = client.advance(elapsed);
        let arrived = client.poll()?;
        header[0] += 1;
        if sent + arrived != 0 {
            ensure!(sent + arrived == 1 && header[1] == 0, "overlapping throws on desktop {}", index + 1);
            // All five recorder processes share the host clock. These timestamps
            // travel through the recording pipes only, never through the relay.
            header[1] = if sent == 1 { 1 } else { 2 };
            let when = if sent == 1 { departure } else { SystemTime::now() };
            let ms = when.duration_since(UNIX_EPOCH)?.as_millis() as u64;
            header[2..].copy_from_slice(&ms.to_le_bytes());
        }
        if elapsed.as_millis() >= frame as u128 * 40 {
            let panel = screen.frame(&mut client.scene, frame, true).unwrap();
            tx.send((header, panel)).map_err(|_| anyhow::anyhow!("recorder closed"))?;
            header = [0; 10];
            frame += 1;
        }
    }
    drop(tx);
    writer.join().expect("panel writer panicked")?;
    Ok(())
}

struct Process(Child);

impl Process {
    fn start(command: &mut Command) -> Result<Self> {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000); // CREATE_NO_WINDOW
        }
        Ok(Self(command.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?))
    }

    fn command(&mut self, byte: u8, response: &mut [u8]) -> Result<()> {
        self.0.stdin.as_mut().unwrap().write_all(&[byte])?;
        self.0.stdout.as_mut().unwrap().read_exact(response)?;
        Ok(())
    }

    fn join(address: &str, index: usize) -> Result<Self> {
        let mut worker = Self::start(Command::new(env::current_exe()?).args(["--desktop", &index.to_string(), address]))?;
        let mut ready = [0];
        worker.0.stdout.as_mut().unwrap().read_exact(&mut ready)?;
        ensure!(ready == *b"+", "desktop did not join");
        println!("Desktop {:02} joined (PID {})", index + 1, worker.0.id());
        Ok(worker)
    }

    fn relay(live: bool) -> Result<(Self, SocketAddr)> {
        let executable = env::current_exe()?;
        let folder = executable.ancestors().nth(2).context("expected a Cargo example directory")?;
        let path = folder.join(format!("sprites-relay{}", env::consts::EXE_SUFFIX));
        let mut command = Command::new(path);
        command.args(["--listen", "127.0.0.1:0"]);
        if live {
            command.args(["--delay-ms", "25"]);
            println!("Independent clocks with 25 ms added to each relay message");
        }
        let mut relay = Self::start(&mut command).context("build sprites-relay before recording")?;
        let mut line = String::new();
        BufReader::new(relay.0.stdout.as_mut().unwrap()).read_line(&mut line)?;
        let address = line.trim().parse().context("relay did not report its address")?;
        println!("Relay {address} (PID {})", relay.0.id());
        Ok((relay, address))
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn exchange(workers: &mut [Process], from: usize) -> Result<usize> {
    // Flush the sender before sampling the other desktops on this same physics tick.
    let mut count = [0];
    workers[from].command(b'S', &mut count)?;
    ensure!(count == [0], "unexpected self delivery");
    let mut to = None;
    for (i, worker) in workers.iter_mut().enumerate() {
        if i != from {
            worker.command(b'S', &mut count)?;
            if count[0] > 0 {
                ensure!(count == [1] && to.replace(i).is_none(), "duplicate arrival");
            }
        }
    }
    to.context("missing arrival")
}

fn record_live(path: &Path, workers: &mut [Process]) -> Result<()> {
    let mut from = None;
    let mut to = None;
    let mut latency = 0;
    let mut updates = [0u32; 5];
    for worker in &mut *workers {
        worker.0.stdin.as_mut().unwrap().write_all(b"R")?;
    }
    network::record(path, |step| {
        let mut snapshot = Snapshot::default();
        if step < FRAMES {
            return Ok(snapshot);
        }
        for (i, worker) in workers.iter_mut().enumerate() {
            let out = worker.0.stdout.as_mut().unwrap();
            let mut header = [0; 10];
            out.read_exact(&mut header)?;
            updates[i] += u32::from(header[0]);
            if header[1] != 0 {
                let event = if header[1] == 1 { &mut from } else { &mut to };
                let ms = u64::from_le_bytes(header[2..].try_into()?);
                ensure!(event.replace((i, ms)).is_none(), "overlapping throws");
            }
            let mut pixels = RgbaImage::new(W as u32, H as u32);
            out.read_exact(&mut pixels)?;
            snapshot.panels.push(Canvas(pixels));
        }
        if let Some(((source, sent), (target, arrived))) = from.zip(to) {
            latency = u16::try_from(arrived.checked_sub(sent).context("recording clock moved backwards")?)?;
            snapshot.crossing = Some((source, target));
            from = None;
            to = None;
        }
        snapshot.latency_ms = Some(latency);
        Ok(snapshot)
    })?;
    println!("Local updates by desktop: {updates:?}");
    ensure!(from.is_none() && to.is_none(), "unpaired delivery");
    Ok(())
}

fn record_fixed(path: &Path, workers: &mut [Process]) -> Result<()> {
    network::record(path, |step| {
        let mut snapshot = Snapshot::default();
        if step > 0 {
            for _ in 0..5 {
                let mut source = None;
                for (i, worker) in workers.iter_mut().enumerate() {
                    let mut count = [0];
                    worker.command(b'T', &mut count)?;
                    if count[0] > 0 {
                        ensure!(
                            count == [1] && source.replace(i).is_none() && snapshot.crossing.is_none(),
                            "unexpected simultaneous throws"
                        );
                    }
                }
                if let Some(from) = source {
                    snapshot.crossing = Some((from, exchange(workers, from)?));
                }
            }
        }
        for worker in &mut *workers {
            if step < FRAMES {
                worker.command(b'F', &mut [0])?;
            } else {
                let mut pixels = RgbaImage::new(W as u32, H as u32);
                worker.command(b'F', &mut pixels)?;
                snapshot.panels.push(Canvas(pixels));
            }
        }
        Ok(snapshot)
    })
}

fn record(path: &Path, address: &str, live: bool) -> Result<()> {
    address.parse::<Endpoint>()?;
    let mut workers = (0..5).map(|index| Process::join(address, index)).collect::<Result<Vec<_>>>()?;
    if live {
        record_live(path, &mut workers)?;
    } else {
        record_fixed(path, &mut workers)?;
    }
    for worker in &mut workers {
        worker.0.stdin.take();
        ensure!(worker.0.wait()?.success(), "desktop exited with an error");
    }
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    let live = args.first().is_some_and(|arg| arg == "--realtime");
    match &args[usize::from(live)..] {
        [flag, index, address] if flag == "--desktop" => desktop(index.parse()?, address.parse()?),
        [path, address] => record(Path::new(path), address, live),
        [path] => {
            let (_relay, address) = Process::relay(live)?;
            record(Path::new(path), &address.to_string(), live)
        }
        _ => bail!("usage: connected [--realtime] <output.gif> [127.0.0.1:7171 | wss://host/v2]"),
    }
}
