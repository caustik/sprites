//! Standalone Sprites relay. Only an explicit hosted launch listens beyond loopback.

#![forbid(unsafe_code)]

use std::env;
use std::net::{Ipv4Addr, SocketAddr};
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use tokio::net::TcpListener;

async fn hosted(port: &str) -> Result<()> {
    let port: u16 = port.parse().context("invalid PORT")?;
    ensure!(port != 0, "PORT must be nonzero");
    #[cfg(unix)]
    let shutdown = {
        use tokio::signal::unix::{SignalKind, signal};
        let mut term = signal(SignalKind::terminate())?;
        async move {
            term.recv().await;
        }
    };
    #[cfg(not(unix))]
    let shutdown = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)).await?;
    println!("Sprites relay listening on port {port} behind a TLS router");
    sprites_relay::serve_hosted(listener, shutdown).await?;
    println!("Sprites relay stopped");
    Ok(())
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let mut address = None;
    let mut delay = Duration::ZERO;
    let mut args = env::args_os().skip(1).peekable();
    if args.len() == 1 && args.peek().is_some_and(|arg| arg == "--hosted") {
        return hosted(&env::var("PORT").context("--hosted requires PORT")?).await;
    }
    while let Some(flag) = args.next() {
        match flag.to_str() {
            Some("--listen") => address = Some(args.next().context("missing address")?.to_string_lossy().parse()?),
            Some("--delay-ms") => delay = Duration::from_millis(args.next().context("missing delay")?.to_string_lossy().parse()?),
            _ => bail!("usage: sprites-relay --hosted | [--listen 127.0.0.1:7171] [--delay-ms 25]"),
        }
    }
    let address: SocketAddr = match address {
        Some(address) => address,
        None => ([127, 0, 0, 1], env::var("PORT").unwrap_or_else(|_| "7171".into()).parse::<u16>()?).into(),
    };
    ensure!(address.ip().is_loopback(), "use a loopback address");
    let listener = TcpListener::bind(address).await?;
    println!("{}", listener.local_addr()?);
    std::io::Write::flush(&mut std::io::stdout())?;
    sprites_relay::serve_with_delay(listener, delay).await
}
