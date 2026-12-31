#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

#[cfg(any(windows, test))]
mod catalog;
#[cfg(any(windows, test))]
mod collection;
#[cfg(windows)]
mod desktop;
mod settings;
#[cfg(test)]
#[path = "../tests/common/mod.rs"]
mod test_support;

use std::collections::{HashMap, hash_map::Entry};
use std::env;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use settings::Setting;
use sprites::{Original, Scene, Sprite, State};

// Keep the opening encounter reproducible in the built-in demo.
const DEMO_SEED: u64 = 7;

const HELP: &str = "\
sprites [--demo] [--no-roam] [--state POSE] [--duration-ms N] [--relay ADDRESS]
        [--gravity on|off|mouse] [--edges bounce|wrap-sides|wrap] [FILE.spr | FILE.spi]...

With no paths, show Pip. --demo adds a star to collect, a second fox and a flying wisp.
Launching again adds to the running scene. Only the first launch sets the time limit,
gravity and screen edges. --state and --no-roam apply to the new arrivals.
Click a sprite to control it with the arrows or WASD. Hold Up to lift, press Space to jump,
or press Down to drop through a ledge. Click away to let it roam again.
Drag and release to throw. Right-click for controls. Double-click to say goodbye.
Double-click the tray fox for Library. Right-click it for Settings or Exit Sprites.
Open sprites lets you select .spr or .spi files. Drop files or folders onto the window
to invite sprites or add collections. Click a preview or drag it onto the desktop.
Surprise me invites a random sprite from the current selection.
Settings controls Auto move, Always on top, Sprite limit, Gravity and Screen edges.
Turn off Auto move to keep physics and keyboard control without roaming.
Setup and Settings share the public network choice. Without a choice, Sprites starts offline.
Closing the window leaves the cast playing. Exit Sprites ends the session.
--relay ADDRESS connects to a specific relay on startup for this session only.
Use 127.0.0.1:7171 locally or wss://host/v2 for a hosted relay.
Gravity and screen edge choices are saved. Flags override them for this session.
--no-roam turns off Roam for this group. --state previews a pose until the first drag.
Gravity pulls down by default. Choose off to coast or mouse to orbit the pointer.
Edges bounce by default. Choose wrap-sides to keep the floor, or wrap for all edges.

Poses: default, stand, walk, run, fly, jump, destroy.
Add -left or -right to each pose except default, e.g. --state walk-left.";

#[derive(Default)]
struct Open {
    paths: Vec<PathBuf>,
    pose: Option<String>,
    demo: bool,
    no_roam: bool,
}

struct Cast {
    sprites: Vec<Sprite>,
    pose: Option<State>,
    seed: Option<u64>,
    origin: Option<(i32, i32)>,
}

// New companions use ordinary local packs. Only Original identities go on the wire.
struct Friend {
    name: &'static str,
    definition: &'static [u8],
    sheet: &'static [u8],
}

macro_rules! friend {
    ($name:literal) => {
        Friend {
            name: $name,
            definition: include_bytes!(concat!("../examples/friends/", $name, ".spr")),
            sheet: include_bytes!(concat!("../examples/friends/", $name, ".png")),
        }
    };
}

const FRIENDS: &[Friend] = &[
    friend!("Moss"),
    friend!("Soot"),
    friend!("Bumble"),
    friend!("Rivet"),
    friend!("Pogo"),
    friend!("Puddle"),
    friend!("Tumble"),
    friend!("Peep"),
    friend!("Fig"),
    friend!("Wick"),
    friend!("Ember"),
    friend!("Luna"),
    friend!("Sir Button"),
    friend!("Orbit"),
    friend!("Reel"),
    friend!("Biscuit"),
];

#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
enum Pack {
    Pip,
    Glint,
    Wisp,
    Friend(usize),
    File(PathBuf),
    Collected(PathBuf, String),
}

impl Open {
    fn load(self) -> Result<Cast> {
        ensure!(!self.demo || self.paths.is_empty(), "use --demo without sprite files");
        let pose = self.pose.as_deref().map(str::parse).transpose()?;
        let packs = if self.demo {
            vec![Pack::Pip, Pack::Glint, Pack::Pip, Pack::Wisp]
        } else if self.paths.is_empty() {
            vec![Pack::Pip]
        } else {
            self.paths.into_iter().map(Pack::File).collect()
        };
        let mut cast = Cast::load(&packs)?;
        cast.pose = pose;
        if self.no_roam {
            cast.seed = None;
        } else if self.demo {
            cast.seed = Some(DEMO_SEED);
        }
        Ok(cast)
    }
}

impl Pack {
    fn load(&self) -> Result<Sprite> {
        match self {
            Self::Pip => Original::Pip.load(),
            Self::Glint => Original::Glint.load(),
            Self::Wisp => Original::Wisp.load(),
            Self::Friend(index) => {
                let friend = &FRIENDS[*index];
                Sprite::embedded(&format!("{}.spr", friend.name), friend.definition, |uri| {
                    ensure!(uri.strip_suffix(".png") == Some(friend.name), "unknown artwork {uri}");
                    Ok(friend.sheet.to_vec())
                })
            }
            Self::File(path) => Sprite::load(path),
            Self::Collected(path, label) => Sprite::load_from_collection(path, label),
        }
    }
}

impl Cast {
    fn load(packs: &[Pack]) -> Result<Self> {
        ensure!(packs.len() <= Scene::MAX_CHARACTERS, "too many sprites in one launch");
        let mut loaded = HashMap::new();
        let mut sprites = Vec::with_capacity(packs.len());
        for pack in packs {
            let sprite = match loaded.entry(pack) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => entry.insert(pack.load()?),
            };
            sprites.push(sprite.clone());
        }
        Ok(Self { sprites, pose: None, seed: Some(std::process::id().into()), origin: None })
    }
}

fn main() -> Result<()> {
    let mut args = env::args_os().skip(1).peekable();
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
        if args.next_if(|arg| arg == "--setup-network").is_some() {
            let path = settings::Preferences::local_path().context("No local settings directory is available")?;
            ensure!(args.len() <= 1, "Unexpected setup argument");
            let choice = match args.next() {
                None => None,
                Some(value) if value == "1" || value == "0" => Some(value == "1"),
                _ => bail!("Invalid network choice"),
            };
            let saved = settings::Preferences::setup_network(path, choice)?;
            if choice.is_none() {
                print!("{}", saved.map_or("unset", |enabled| if enabled { "1" } else { "0" }));
            }
            return Ok(());
        }
        if args.next_if(|arg| arg == "--open").is_some() {
            return desktop::open_files(args.map(PathBuf::from).collect());
        }
        // Explorer starts a GUI application. Keep help and diagnostics in the invoking terminal.
        unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
    }

    let mut open = Open::default();
    let mut duration = None;
    let mut relay = None;
    let mut overrides = Vec::new();
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--help" | "-h") => {
                println!("{HELP}");
                return Ok(());
            }
            Some("--demo") => open.demo = true,
            Some("--no-roam") => open.no_roam = true,
            Some("--relay") => {
                let value = args.next().context("--relay needs a loopback address and port or wss://host/v2")?;
                relay = Some(value.into_string().ok().context("invalid relay address")?);
            }
            Some(flag @ ("--gravity" | "--edges")) => {
                let value = args.next();
                let setting = value.as_ref().and_then(|v| v.to_str()).and_then(|v| Setting::parse(&flag[2..], v));
                overrides.push(setting.context(if flag == "--gravity" {
                    "--gravity needs on, off or mouse"
                } else {
                    "--edges needs bounce, wrap-sides or wrap"
                })?);
            }
            Some("--state") => {
                let value = args.next().context("--state needs a pose")?;
                open.pose = Some(value.to_str().filter(|s| !s.is_empty()).context("invalid pose")?.to_owned());
            }
            Some("--duration-ms") => {
                let value = args.next().context("--duration-ms needs a number")?;
                duration = Some(Duration::from_millis(value.to_string_lossy().parse().context("invalid duration")?));
            }
            Some("--") => {
                open.paths.extend(args.map(PathBuf::from));
                break;
            }
            Some(flag) if flag.starts_with('-') => bail!("unknown option {flag}\n{HELP}"),
            _ => open.paths.push(arg.into()),
        }
    }

    #[cfg(windows)]
    return desktop::run(open, duration, &overrides, relay.as_deref().map(str::parse).transpose()?);
    #[cfg(not(windows))]
    {
        let _ = (open.load()?, duration, overrides, relay);
        bail!("the desktop preview currently requires Windows")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sprites::Facing;

    #[test]
    fn bundled_friends_match_their_local_packs_and_have_distinct_portraits() {
        use std::collections::HashSet;

        let folder = PathBuf::from("examples/friends");
        let mut files: HashSet<_> = std::fs::read_dir(&folder)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "spr"))
            .collect();
        let mut portraits = HashSet::new();
        for (id, friend) in FRIENDS.iter().enumerate() {
            let path = folder.join(format!("{}.spr", friend.name));
            assert!(files.remove(&path), "{}", friend.name);
            let embedded = Pack::Friend(id).load().unwrap();
            let local = Sprite::load(path).unwrap();
            assert_eq!(embedded.credits(), local.credits());
            assert!(!embedded.credits().is_empty());
            let preview = embedded.preview();
            let first = preview.sample(Duration::ZERO);
            assert!(portraits.insert(first.image.clone()), "{}", friend.name);
            assert_eq!(first.image, local.preview().sample(Duration::ZERO).image);
            assert_ne!(first.image, preview.sample(first.remaining.unwrap()).image, "{}", friend.name);
        }
        assert!(files.is_empty(), "unlisted packs: {files:?}");
    }

    #[test]
    fn bundled_walkers_keep_a_foot_on_the_window() {
        use sprites::{Controls, Desktop, Window};

        let ledge = Window { id: 1, bounds: [50, 200, 1950, 400], solid: true };
        let friends = FRIENDS.iter().enumerate().map(|(i, friend)| (friend.name, Pack::Friend(i)));
        for (name, pack) in std::iter::once(("Pip", Pack::Pip)).chain(friends) {
            let sprite = pack.load().unwrap();
            let mut scene = Scene::new(Desktop::new([[0, 0, 2000, 480]]).unwrap().with_windows(vec![ledge]));
            let y = ledge.bounds[1] - sprite.dimensions().1 as i32;
            let id = scene.add(&sprite, (900, y), None, None);
            // Two seconds of walking and four at rest cover the longest cycles in both directions.
            for ms in (0..12_000).step_by(8) {
                let keys = Controls { right: ms < 2000, left: (6000..8000).contains(&ms), ..Controls::default() };
                scene.control(Some((id, keys)));
                let now = Duration::from_millis(ms + 8);
                scene.advance(now);
                let pose = scene.get(id).unwrap().pose();
                if matches!(pose, State::Fly(_)) {
                    break;
                }
                let (_, (_, top), frame) = scene.frames().next().unwrap();
                assert_eq!(top, y, "{name} {pose:?} at {now:?}");
                assert!(frame.image.rows().next_back().unwrap().any(|pixel| pixel[3] != 0), "{name} {pose:?} at {now:?}");
            }
        }
    }

    #[test]
    fn friends_take_keyboard_control_wrap_locally_and_play_their_farewells() {
        use sprites::{Controls, Desktop, ScreenEdges};

        for (index, friend) in FRIENDS.iter().enumerate() {
            let sprite = Pack::Friend(index).load().unwrap();
            let mut scene = Scene::new(Desktop::new([[0, 0, 320, 240]]).unwrap());
            scene.set_screen_edges(ScreenEdges::WrapSides);
            let start = 319 - sprite.dimensions().0 as i32;
            let id = scene.add(&sprite, (start, 240 - sprite.dimensions().1 as i32), None, Some(42));
            assert!(scene.get(id).unwrap().roaming());
            scene.control(Some((id, Controls { right: true, ..Default::default() })));
            // Wait for the entire canvas to leave, even at a tortoise's walking pace.
            let mut now = Duration::ZERO;
            while scene.get(id).unwrap().position().0 >= 0 {
                now += Duration::from_millis(16);
                assert!(now < Duration::from_secs(2), "{}", friend.name);
                scene.send_flights(now, |_| panic!("{} left the device", friend.name));
            }
            let body = scene.get(id).unwrap();
            assert!(matches!(body.pose(), State::Walk(_) | State::Run(_) | State::Fly(_)));
            scene.destroy(id);
            scene.advance(now + Duration::from_millis(400));
            assert!(matches!(scene.get(id).unwrap().pose(), State::Destroy(_)));
            scene.advance(now + Duration::from_secs(2));
            assert_eq!(scene.frames().count(), 0);
        }
    }

    #[test]
    fn demo_collects_a_star_and_its_heart_disappears() {
        use sprites::Desktop;
        let demo = Open { demo: true, ..Open::default() }.load().unwrap().sprites;
        let mut scene = Scene::new(Desktop::new([[0, 0, 1280, 820]]).unwrap());
        let mut ids = Vec::new();
        let mut x = 32;
        for (index, sprite) in demo.iter().enumerate() {
            let (width, height) = sprite.dimensions();
            ids.push(scene.add(sprite, (x, 205 - height as i32), None, Some(DEMO_SEED + index as u64)));
            x += width as i32 + 16;
        }
        let mut heart = false;
        for tick in 0..250 {
            scene.advance(Duration::from_millis(16 * tick));
            heart |= scene.frames().any(|(id, _, _)| !ids.contains(&id));
        }
        assert!(heart);
        assert!(scene.get(ids[1]).is_none());
        assert_eq!(scene.frames().count(), 3);
        assert!(scene.frames().all(|(id, _, _)| ids.contains(&id)));
    }

    #[test]
    fn embedded_demo_matches_the_pack_and_repeated_paths_share_artwork() {
        let demo = Open { demo: true, ..Open::default() }.load().unwrap().sprites;
        assert_eq!(demo.len(), 4);
        let first_frame = |pack: &Sprite| pack.play(State::Default).sample(Duration::ZERO).unwrap().image;
        assert!(std::sync::Arc::ptr_eq(&first_frame(&demo[0]), &first_frame(&demo[2])));
        let copies = Open { paths: vec!["examples/pip.spr".into(), "examples/pip.spr".into()], ..Open::default() }.load().unwrap().sprites;
        assert!(std::sync::Arc::ptr_eq(&first_frame(&copies[0]), &first_frame(&copies[1])));
        let walker = demo[0].play(State::Walk(Facing::Right));
        let first = walker.sample(Duration::ZERO).unwrap();
        let next = walker.sample(first.remaining.unwrap()).unwrap();
        assert_ne!(first.image, next.image);
        let left = copies[0].play(State::Walk(Facing::Left));
        assert_eq!(*left.sample(Duration::ZERO).unwrap().image, image::imageops::flip_horizontal(first.image.as_ref()));
    }
}
