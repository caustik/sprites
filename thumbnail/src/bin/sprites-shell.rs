//! Explicit, per-user maintenance from Sprites settings or the command line.

#[cfg(windows)]
mod settings;

#[cfg(windows)]
use sprites_thumbnails::registration::{
    self,
    Handler::{Icons, Thumbnails},
};

#[cfg(windows)]
fn main() -> anyhow::Result<()> {
    let mut args = std::env::args_os().skip(1);
    match args.next().as_deref().and_then(|s| s.to_str()) {
        Some("install") if args.len() == 0 => Thumbnails.set(true)?,
        Some("install") if args.len() == 1 && args.next().is_some_and(|option| option == "--icons") => registration::previews(true)?,
        Some("open-with") if args.len() == 1 => match args.next().as_deref().and_then(|s| s.to_str()) {
            Some("install") => registration::open_with(true)?,
            Some("uninstall") => registration::open_with(false)?,
            _ => anyhow::bail!("Usage: sprites-shell open-with install | uninstall"),
        },
        Some("uninstall") if args.len() == 0 => registration::previews(false)?,
        Some("cleanup") if args.len() == 0 => registration::cleanup()?,
        Some("status") if args.next().is_none() => {
            println!("Thumbnails: {}", Thumbnails.installed()?);
            println!("Per-file icons: {}", Icons.installed()?);
            println!("Open with Sprites: {}", registration::open_with_installed()?);
        }
        Some("settings") if args.len() == 0 => settings::show()?,
        Some("render") if (2..=3).contains(&args.len()) => {
            let path = args.next().unwrap();
            let sizes = args.map(|value| value.to_string_lossy().parse()).collect::<Result<Vec<u32>, _>>()?;
            sprites_thumbnails::render(std::path::Path::new(&path), &sizes, std::io::stdout().lock())?;
        }
        _ => anyhow::bail!(
            "Usage: sprites-shell install [--icons] | status | uninstall | cleanup\n       sprites-shell open-with install | uninstall\n       sprites-shell settings"
        ),
    }
    Ok(())
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Explorer integration requires Windows.");
}
