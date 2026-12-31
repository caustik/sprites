//! Translate the string-valued .spr/.spi format at load time. No JSON reaches playback.

use std::collections::{BTreeMap, HashMap, HashSet, hash_map::Entry};
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::roam::Personality;
use crate::sheet::{self, Transform};
use crate::terrain::Rect;
use crate::{Behavior, Clip, Credit, Frame, Pack, Shape, Source, Spawn, Sprite, State};

const DEFAULT: &str = "SPRITE_STATE_DEFAULT";
const MAX_FRAMES: usize = 4096;
const MAX_SHEET_BYTES: usize = 32 * 1024 * 1024;

type Asset = (Vec<u8>, Option<Source>);

fn read_file(path: &Path, limit: usize) -> Result<Vec<u8>> {
    let file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
    let metadata = file.metadata()?;
    ensure!(metadata.is_file(), "expected a regular file");
    ensure!(metadata.len() <= limit as u64, "{} exceeds the file size limit", path.display());
    // The file can still grow after the metadata check.
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= limit, "{} exceeds the file size limit", path.display());
    Ok(bytes)
}

// The library, startup picker and network all use this catalog. The first
// three packs share sheets and effects. Each friend brings its own sheet.
macro_rules! friends {
    ($($id:ident => $name:literal),+ $(,)?) => {
        /// Characters shipped with Sprites.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        pub enum Original {
            /// The collectible star.
            Glint,
            /// The fox.
            Pip,
            /// The flying light.
            Wisp,
            $(#[doc = $name] #[serde(rename = $name)] $id,)+
        }

        impl Original {
            /// Display order in Pip & friends.
            pub const ALL: &[Self] = &[Self::Glint, Self::Pip, Self::Wisp, $(Self::$id,)+];

            /// The name shown in Sprite info.
            pub fn filename(self) -> &'static str {
                match self {
                    Self::Glint => "Glint.spr",
                    Self::Pip => "Pip.spr",
                    Self::Wisp => "Wisp.spr",
                    $(Self::$id => concat!($name, ".spr"),)+
                }
            }

            /// Stable name shared across desktops, independent of library order.
            pub fn name(self) -> &'static str {
                self.filename().strip_suffix(".spr").unwrap()
            }

            /// Load this character and its artwork without opening any files.
            pub fn load(self) -> Result<Sprite> {
                let definition: &[u8] = match self {
                    Self::Glint => include_bytes!("../examples/glint.spr"),
                    Self::Pip => include_bytes!("../examples/pip.spr"),
                    Self::Wisp => include_bytes!("../examples/wisp.spr"),
                    $(Self::$id => include_bytes!(concat!("../examples/friends/", $name, ".spr")),)+
                };
                Sprite::with_assets(Source::Original(self), definition, |uri| {
                    Ok(match uri {
                        "pip.png" => include_bytes!("../examples/pip.png").to_vec(),
                        "lights.png" => include_bytes!("../examples/lights.png").to_vec(),
                        "wish.spi" => include_bytes!("../examples/wish.spi").to_vec(),
                        $(concat!($name, ".png") => include_bytes!(concat!("../examples/friends/", $name, ".png")).to_vec(),)+
                        _ => anyhow::bail!("unknown built-in asset {uri}"),
                    })
                })
            }
        }
    };
}

friends! {
    Moss => "Moss",
    Soot => "Soot",
    Bumble => "Bumble",
    Rivet => "Rivet",
    Pogo => "Pogo",
    Puddle => "Puddle",
    Tumble => "Tumble",
    Peep => "Peep",
    Fig => "Fig",
    Wick => "Wick",
    Ember => "Ember",
    Luna => "Luna",
    SirButton => "Sir Button",
    Orbit => "Orbit",
    Reel => "Reel",
    Biscuit => "Biscuit",
}

impl Sprite {
    /// Maximum byte length of each definition, including children.
    pub const MAX_DEFINITION_BYTES: usize = 2 * 1024 * 1024;

    /// Load a local definition and resolve sheets and child definitions inside its directory.
    pub fn load(path: impl AsRef<Path>) -> Result<Self> {
        Self::load_checked(path.as_ref(), |_| Ok(()))
    }

    /// Load a local pack with the name of the collection it was picked from.
    pub fn load_from_collection(path: &Path, collection: &str) -> Result<Self> {
        Self::load_file(path, Some(collection.into()), |_| Ok(()))
    }

    /// Apply the host's local file policy to the definition and each relative
    /// reference before resolving links or opening files.
    pub fn load_checked(path: &Path, check: impl Fn(&Path) -> Result<()>) -> Result<Self> {
        Self::load_file(path, None, check)
    }

    fn load_file(path: &Path, collection: Option<Arc<str>>, check: impl Fn(&Path) -> Result<()>) -> Result<Self> {
        check(path)?;
        let definition = read_file(path, Self::MAX_DEFINITION_BYTES)?;
        let file = path.canonicalize()?;
        let directory = file.parent().context("missing pack directory")?;
        // Hash the bytes we decode, once per relative reference. Sorting makes
        // identity independent of load order, the host directory and local labels.
        let mut assets = BTreeMap::new();
        let mut sprite = Self::decode(&definition, Some(Source::File(file.clone())), collection, |uri, limit| {
            let asset = directory.join(uri);
            check(&asset)?;
            let asset = asset.canonicalize()?;
            ensure!(asset.starts_with(directory), "asset outside the pack");
            let bytes = read_file(&asset, limit)?;
            assets.insert(uri.to_owned(), Sha256::digest(&bytes));
            Ok((bytes, Some(Source::File(asset))))
        })
        .with_context(|| format!("loading {}", path.display()))?;
        let mut hash = Sha256::new();
        hash.update(Sha256::digest(&definition));
        for (uri, digest) in assets {
            hash.update((uri.len() as u64).to_le_bytes());
            hash.update(uri);
            hash.update(digest);
        }
        Arc::get_mut(&mut sprite.0).unwrap().fingerprint = Some(hash.finalize().into());
        Ok(sprite)
    }

    /// Read sheets and child definitions relative to the root pack, decoding shared sheets once.
    pub fn from_bytes(definition: &[u8], mut read_asset: impl FnMut(&str) -> Result<Vec<u8>>) -> Result<Self> {
        Self::decode(definition, None, None, |uri, _| Ok((read_asset(uri)?, None)))
    }

    /// Load a named definition from the application's built-in collection.
    pub fn embedded(name: &str, definition: &[u8], read_asset: impl FnMut(&str) -> Result<Vec<u8>>) -> Result<Self> {
        Self::with_assets(Source::Embedded(name.into()), definition, read_asset)
    }

    fn with_assets(source: Source, definition: &[u8], mut read_asset: impl FnMut(&str) -> Result<Vec<u8>>) -> Result<Self> {
        Self::decode(definition, Some(source), None, |uri, _| Ok((read_asset(uri)?, Some(Source::Embedded(uri.into())))))
    }

    fn decode(
        definition: &[u8],
        source: Option<Source>,
        collection: Option<Arc<str>>,
        read_asset: impl FnMut(&str, usize) -> Result<Asset>,
    ) -> Result<Self> {
        Loader {
            read_asset,
            sheets: HashMap::new(),
            decoded: sheet::limits(),
            rendered: sheet::limits(),
            fitted: sheet::limits(),
            stack: Vec::new(),
            remaining: 64,
            collection,
        }
        .decode(definition, "", source)
    }
}

impl Credit {
    // Optional attribution must never make an otherwise playable legacy pack fail.
    fn read(value: &Value) -> Option<Self> {
        let field = |key: &str| value.get(key).and_then(Value::as_str).unwrap_or("").trim().to_owned();
        let description = field("description");
        let url = field("url");
        (!description.is_empty() || !url.is_empty()).then_some(Self { description, url })
    }
}

impl Behavior {
    fn read(meta: &Value) -> Self {
        let contains = |key: &str, name: &str| meta[key].as_array().is_some_and(|list| list.iter().any(|item| item == name));
        let flag = |name: &str| contains("flags", name);
        Self {
            personality: match meta["personality"].as_str() {
                Some("curious") => Personality::Curious,
                Some("sleepy") => Personality::Sleepy,
                Some("bouncy") => Personality::Bouncy,
                _ => Personality::Ordinary,
            },
            fixed: flag("disablePhysics"),
            ignore_windows: flag("disableWindowCollide"),
            ignore_sprites: flag("disableSpriteCollide"),
            collector: flag("isCollector"),
            item: flag("isItem"),
            fade: flag("doFadeOut"),
            mortal: contains("actions", "death"),
            walk: contains("actions", "walk"),
            fly: contains("actions", "fly"),
            jump: !flag("disableJump"),
        }
    }
}

// The whole tree shares sheet and allocation limits. Validate it before opening any windows.
struct Loader<F> {
    read_asset: F,
    sheets: HashMap<String, Vec<image::Frame>>,
    decoded: image::Limits,
    rendered: image::Limits,
    fitted: image::Limits,
    stack: Vec<String>,
    remaining: usize,
    collection: Option<Arc<str>>,
}

impl<F: FnMut(&str, usize) -> Result<Asset>> Loader<F> {
    fn decode(&mut self, definition: &[u8], prefix: &str, source: Option<Source>) -> Result<Sprite> {
        ensure!(definition.len() <= Sprite::MAX_DEFINITION_BYTES, "definition too large");
        ensure!(self.stack.len() <= 8 && self.remaining > 0, "spawn tree exceeds pack limit");
        self.remaining -= 1;
        let document: Value = serde_json::from_slice(definition.strip_prefix(b"\xef\xbb\xbf").unwrap_or(definition))?;
        let sections = document.as_object().context("expected an object of sprite states")?;
        let defaults = sections.get(DEFAULT).filter(|v| v.is_object()).context("missing SPRITE_STATE_DEFAULT")?;
        let meta = &document["SPRITE_META_DATA"];
        let behavior = Behavior::read(meta);
        let fixtures = Fields { defaults, head: defaults, item: None }.fixtures(&mut self.fitted)?;
        let mut clips = HashMap::new();
        let mut keep_previous = HashSet::new();

        for (name, head) in sections {
            let Some(state) = name.strip_prefix("SPRITE_STATE_").and_then(|suffix| suffix.parse::<State>().ok()) else {
                continue;
            };
            ensure!(head.is_object(), "expected an object for {name}");
            let base = Fields { defaults, head, item: None };
            let chain = base.chain(name, sections)?;
            // The original merged the last item's playback flags into the completed pose.
            let pose = chain.last().unwrap_or(&base);
            if pose.flag("usePrevious")? {
                ensure!(state != State::Default, "default state cannot depend on a previous pose");
                keep_previous.insert(state);
                continue;
            }
            clips.insert(state, self.render(name, prefix, state, *pose, chain)?);
        }
        sheet::fit_canvas(clips.values_mut(), &mut self.fitted)?;
        if fixtures.is_none() && !behavior.fixed && !behavior.ignore_sprites {
            for frame in clips.values_mut().flat_map(|clip| &mut clip.frames) {
                Arc::get_mut(&mut frame.shape)
                    .expect("frames are private until the pack is fitted")
                    .trace(&frame.image, &mut self.fitted)?;
            }
        }
        let children = self.children(meta, prefix)?;
        let clips = clips.into_iter().map(|(state, clip)| (state, Arc::new(clip))).collect();
        let badge = meta["badge"].as_str().filter(|name| !name.is_empty() && name.len() <= 32).map(Into::into);
        let credits = meta["credits"].as_array().into_iter().flatten().filter_map(Credit::read).collect();
        let collection = self.collection.clone();
        Ok(Sprite(Arc::new(Pack {
            clips,
            keep_previous,
            badge,
            source,
            fingerprint: None,
            collection,
            credits,
            behavior,
            fixtures: fixtures.map(Arc::new),
            children,
        })))
    }

    fn render(&mut self, name: &str, prefix: &str, state: State, pose: Fields<'_>, chain: Vec<Fields<'_>>) -> Result<Clip> {
        let walk_multiplier: f64 = pose.string("walkMultiplier")?.unwrap_or("1").parse().context("invalid walkMultiplier")?;
        ensure!(walk_multiplier.is_finite() && walk_multiplier >= 0.0, "invalid walkMultiplier");
        let once = pose.flag("autoClose")? || matches!(state, State::Destroy(_));
        let mut clip = Clip { frames: Vec::with_capacity(chain.len()), once, walk_multiplier };
        for (index, fields) in chain.into_iter().enumerate() {
            let sheet = match self.sheets.entry(format!("{prefix}{}", fields.uri()?)) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => {
                    let uri = entry.key();
                    let (bytes, _) = (self.read_asset)(uri, MAX_SHEET_BYTES).with_context(|| format!("reading sheet {uri}"))?;
                    ensure!(bytes.len() <= MAX_SHEET_BYTES, "sheet too large");
                    let frames = sheet::decode(bytes, &mut self.decoded).with_context(|| format!("decoding sheet {uri}"))?;
                    entry.insert(frames)
                }
            };
            clip.append(sheet, fields, &mut self.rendered).with_context(|| format!("rendering {name} frame {index}"))?;
        }
        Ok(clip)
    }

    fn children(&mut self, meta: &Value, prefix: &str) -> Result<Vec<Spawn>> {
        let Some(spawn) = meta.get("spawn") else { return Ok(Vec::new()) };
        let spawn = spawn.as_array().context("spawn must be an array")?;
        ensure!(spawn.len() <= self.remaining, "spawn tree exceeds pack limit");
        let mut children = Vec::with_capacity(spawn.len());
        for child in spawn {
            let fields = Fields { defaults: child, head: child, item: None };
            let path = format!("{prefix}{}", fields.uri()?);
            ensure!(!self.stack.contains(&path), "recursive spawn {path}");
            let signed = |name| -> Result<i32> { Ok(fields.string(name)?.unwrap_or("0").parse()?) };
            let offset = (signed("spawnX")?, signed("spawnY")?);
            let burst = fields.flag("spawnExplode")?;
            let (data, child_source) =
                (self.read_asset)(&path, Sprite::MAX_DEFINITION_BYTES).with_context(|| format!("reading child {path}"))?;
            self.stack.push(path.clone());
            let folder = path.rfind('/').map_or("", |i| &path[..=i]);
            let sprite_child = self.decode(&data, folder, child_source).with_context(|| format!("decoding child {path}"))?;
            self.stack.pop();
            children.push(Spawn { sprite: sprite_child, offset, burst });
        }
        Ok(children)
    }
}

impl Clip {
    fn append(&mut self, sheet: &[image::Frame], fields: Fields<'_>, budget: &mut image::Limits) -> Result<()> {
        ensure!(self.frames.len() + sheet.len() <= MAX_FRAMES, "too many frames");
        let transform = fields.transform()?;
        let delay = Duration::from_millis(fields.number("frameDelay", 0)?.into());
        let mut end = self.frames.last().map_or(Duration::ZERO, |frame| frame.end);
        for source in sheet {
            let delay = if sheet.len() > 1 { source.delay().into() } else { delay };
            // Untimed frames advanced once per tick. Use a fixed nominal tick on every display.
            end += if delay.is_zero() { Duration::from_nanos(16_666_667) } else { delay };
            let image = transform.apply(source.buffer(), budget)?;
            self.frames.push(Frame { image: Arc::new(image), end, shape: Arc::new(Shape::new(transform.magnification)) });
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct Fields<'a> {
    defaults: &'a Value,
    head: &'a Value,
    item: Option<&'a Value>,
}

impl<'a> Fields<'a> {
    fn chain(self, name: &str, sections: &'a Map<String, Value>) -> Result<Vec<Self>> {
        if !self.flag("isChain")? {
            return Ok(vec![self]);
        }
        let mut chain = Vec::new();
        for index in 0.. {
            let Some(item) = sections.get(&format!("{name}_{index}")) else { break };
            ensure!(index < MAX_FRAMES, "too many frames");
            ensure!(item.is_object(), "expected an object for {name}_{index}");
            // Siblings inherit the head. Crop overrides never leak into the next item.
            chain.push(Fields { item: Some(item), ..self });
        }
        let mut indices = sections.keys().filter_map(|key| key.strip_prefix(name)?.strip_prefix('_')?.parse::<usize>().ok());
        ensure!(indices.all(|index| index < chain.len()), "missing frame {name}_{}", chain.len());
        // A usePrevious pose can inherit isChain without supplying artwork.
        ensure!(!chain.is_empty() || self.flag("usePrevious")?, "empty chain in {name}");
        Ok(chain)
    }

    fn uri(&self) -> Result<String> {
        let uri = self.string("uri")?.context("missing asset uri")?.replace('\\', "/");
        ensure!(
            !uri.starts_with('/') && !uri.ends_with('/') && !uri.ends_with("/.") && !uri.contains([':', '\0']),
            "expected a relative asset path, got {uri:?}"
        );
        // Use one key for equivalent sheet references and recursive spawn checks.
        let mut path = String::new();
        for part in uri.split('/').filter(|part| !part.is_empty() && *part != ".") {
            ensure!(part != "..", "expected a relative asset path, got {uri:?}");
            if !path.is_empty() {
                path.push('/');
            }
            path.push_str(part);
        }
        ensure!(!path.is_empty(), "missing asset filename");
        Ok(path)
    }

    fn string(&self, key: &str) -> Result<Option<&str>> {
        self.item
            .and_then(|v| v.get(key))
            .or_else(|| self.head.get(key))
            .or_else(|| self.defaults.get(key))
            .map(|value| value.as_str().with_context(|| format!("expected a string for {key}")))
            .transpose()
    }

    fn number(&self, key: &str, default: u32) -> Result<u32> {
        match self.string(key)? {
            Some(value) => value.parse().with_context(|| format!("invalid {key} {value:?}")),
            None => Ok(default),
        }
    }

    fn flag(&self, key: &str) -> Result<bool> {
        Ok(self.number(key, 0)? != 0)
    }

    // The original client read a single set of boxes from the default state.
    // They are relative to the fitted canvas and stay fixed when a pose flips.
    fn fixtures(&self, budget: &mut image::Limits) -> Result<Option<Shape>> {
        let Some(value) = self.defaults.get("fixtures") else { return Ok(None) };
        let mut shape = Shape::new(self.magnification()?);
        let scale = f64::from(shape.pixel_size);
        for entry in value.as_array().context("fixtures must be an array")? {
            let coordinate = |key: &str| -> Result<f64> {
                let value = entry[key].as_str().with_context(|| format!("missing fixture {key}"))?;
                Ok(f64::from(value.parse::<i32>().with_context(|| format!("invalid fixture {key}"))?) * scale)
            };
            let (left, top) = (coordinate("x")?, coordinate("y")?);
            let (width, height) = (coordinate("w")?, coordinate("h")?);
            ensure!(width > 0.0 && height > 0.0, "fixture dimensions must be positive");
            shape.add(Rect { left, top, right: left + width, bottom: top + height }, budget)?;
        }
        Ok((!shape.parts.is_empty()).then_some(shape))
    }

    fn magnification(&self) -> Result<u32> {
        let multiplier = self.number("sizeMultiplier", 1)?;
        let divider = self.number("sizeDivider", 1)?;
        ensure!(multiplier > 0 && divider > 0, "scale must be positive");
        // Only exact whole-pixel enlargements survive the legacy ratio.
        Ok(if multiplier.is_multiple_of(divider) { multiplier / divider } else { 1 })
    }

    fn transform(&self) -> Result<Transform> {
        Ok(Transform {
            crop: [self.number("cropX", 0)?, self.number("cropY", 0)?, self.number("cropW", 0)?, self.number("cropH", 0)?],
            offset: [self.number("offsX", 0)?, self.number("offsY", 0)?],
            magnification: self.magnification()?,
            flip: self.flag("flipX")?,
            key: u32::from_str_radix(self.string("transparent")?.unwrap_or("0"), 16).context("invalid transparency color")?,
        })
    }
}
