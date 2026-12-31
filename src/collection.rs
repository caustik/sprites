//! The built-in cast and each local folder have independent indexes and shuffle rounds.

use crate::Pack;
use anyhow::{Context, Result, ensure};
use sprites::{Fingerprint, Original, Sprite};
use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, Weak, mpsc};
use std::thread;

pub(crate) struct Entry {
    pub name: String,
    pub pack: Pack,
    fingerprint: Option<Fingerprint>,
}

impl Entry {
    // Validate one pack at a time, including spawn dependencies. Release the
    // artwork immediately and let the normal arrival loader open the chosen pack.
    fn read(path: &Path) -> Result<Self, &'static str> {
        let sprite = Sprite::load(path).map_err(|error| match error.downcast_ref::<io::Error>().map(io::Error::kind) {
            Some(io::ErrorKind::NotFound) => "missing file",
            Some(io::ErrorKind::PermissionDenied) => "access denied",
            _ => "invalid sprite",
        })?;
        let name = path.file_stem().ok_or("missing name")?.to_string_lossy().into_owned();
        Ok(Self { name, pack: Pack::File(path.to_owned()), fingerprint: sprite.fingerprint() })
    }
}

pub(crate) struct Index {
    canonical_root: Option<PathBuf>,
    pub entries: Vec<Entry>,
    pub skipped: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Pick {
    Named { collection: usize, entry: usize },
    Surprise,
    SurpriseFrom(usize),
}

// Never follow a link out of the selected tree or descend into a junction loop.
fn accessible(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        sprites_windows::accessible(metadata)
    }
    #[cfg(not(windows))]
    {
        !metadata.is_symlink()
    }
}

impl Index {
    // Startup needs candidates before the background scan has decoded every sheet.
    fn files(root: &Path, cancelled: &impl Fn() -> bool, mut skip: impl FnMut(&Path, &str)) -> Result<Vec<PathBuf>> {
        #[cfg(windows)]
        let metadata = sprites_windows::inspect(&std::path::absolute(root)?)?;
        #[cfg(not(windows))]
        let metadata = root.symlink_metadata()?;
        ensure!(metadata.is_dir() && accessible(&metadata), "Choose a local folder without a link or junction");
        let mut folders = vec![root.to_owned()];
        let mut paths = Vec::new();
        while let Some(folder) = folders.pop() {
            ensure!(!cancelled(), "Collection scan cancelled");
            let contents = match fs::read_dir(&folder) {
                Ok(contents) => contents,
                Err(error) if folder == root => return Err(error.into()),
                Err(_) => {
                    skip(&folder, "unreadable folder");
                    continue;
                }
            };
            for item in contents {
                ensure!(!cancelled(), "Collection scan cancelled");
                let Ok(item) = item else {
                    skip(&folder, "unreadable entry");
                    continue;
                };
                let path = item.path();
                let Ok(metadata) = item.metadata() else {
                    skip(&path, "unreadable entry");
                    continue;
                };
                if !accessible(&metadata) {
                    continue;
                }
                if metadata.is_dir() {
                    folders.push(path);
                } else if metadata.is_file() && path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("spr")) {
                    paths.push(path);
                }
            }
        }
        Ok(paths)
    }

    fn read(root: &Path, cancelled: impl Fn() -> bool) -> Result<Self> {
        let mut skipped = Vec::new();
        let mut skip = |path: &Path, reason: &str| {
            let relative = path.strip_prefix(root).unwrap_or(path);
            skipped.push(format!("{}  ({reason})", relative.display()));
        };
        let paths = Self::files(root, &cancelled, &mut skip)?;
        let canonical_root = root.canonicalize().ok();
        let mut entries = Vec::new();
        for path in paths {
            ensure!(!cancelled(), "Collection scan cancelled");
            match Entry::read(&path) {
                Ok(entry) => entries.push(entry),
                Err(reason) => skip(&path, reason),
            }
        }
        skipped.sort();
        let mut index = Self { canonical_root, entries, skipped };
        index.sort_names(root)?;
        Ok(index)
    }

    fn sort_names(&mut self, root: &Path) -> Result<()> {
        self.entries.sort_by_cached_key(|entry| (entry.name.to_lowercase(), entry.pack.clone()));
        for group in self.entries.chunk_by_mut(|a, b| a.name.to_lowercase() == b.name.to_lowercase()) {
            if group.len() > 1 {
                for entry in group {
                    let Pack::File(path) = &entry.pack else { continue };
                    let relative = path.strip_prefix(root)?;
                    let parent = relative.parent().context("Missing sprite folder")?;
                    if !parent.as_os_str().is_empty() {
                        entry.name = format!("{}  ({})", entry.name, parent.display());
                    }
                }
            }
        }
        Ok(())
    }
}

pub(crate) struct Collection {
    pub folder: Option<PathBuf>,
    index: Arc<OnceLock<Result<Index>>>,
    shuffle: Shuffle,
}

impl Collection {
    fn originals() -> Self {
        let entries = Original::ALL
            .iter()
            .map(|&original| Entry { name: original.name().into(), pack: Pack::Original(original), fingerprint: None })
            .collect();
        let index = OnceLock::from(Ok(Index { canonical_root: None, entries, skipped: Vec::new() }));
        Self { folder: None, index: Arc::new(index), shuffle: Shuffle::default() }
    }

    pub(crate) fn index(&self) -> Option<&Result<Index>> {
        self.index.get()
    }

    #[cfg(test)]
    pub(crate) fn wait_for_index(&self) -> &Index {
        self.index.wait().as_ref().unwrap()
    }

    fn entries(&self) -> &[Entry] {
        match self.index() {
            Some(Ok(index)) => &index.entries,
            _ => &[],
        }
    }
}

// Dropping the destination retires queued work. An active folder scan can
// check for cancellation between files. Neither worker owns a native window.
pub(crate) struct Worker<Input, Output> {
    queue: mpsc::Sender<(Input, Weak<OnceLock<Output>>)>,
}

impl<Input: Send + 'static, Output: Send + Sync + 'static> Worker<Input, Output> {
    pub(crate) fn start(name: &str, run: fn(Input, &dyn Fn() -> bool) -> Output) -> Result<Self> {
        let (queue, jobs) = mpsc::channel::<(Input, Weak<OnceLock<Output>>)>();
        thread::Builder::new().name(name.into()).spawn(move || {
            for (input, destination) in jobs {
                let cancelled = || destination.strong_count() == 0;
                if !cancelled() {
                    let result = run(input, &cancelled);
                    if let Some(slot) = destination.upgrade() {
                        let _ = slot.set(result);
                    }
                }
            }
        })?;
        Ok(Self { queue })
    }

    pub(crate) fn submit(&self, input: Input) -> Result<Arc<OnceLock<Output>>> {
        let slot = Arc::new(OnceLock::new());
        self.queue.send((input, Arc::downgrade(&slot))).map_err(|_| anyhow::anyhow!("Loader stopped"))?;
        Ok(slot)
    }
}

pub(crate) struct Library {
    collections: Vec<Collection>,
    scanner: Option<Worker<PathBuf, Result<Index>>>,
    rotation: Shuffle,
    opened: HashMap<Fingerprint, PathBuf>,
}

impl Default for Library {
    fn default() -> Self {
        Self { collections: vec![Collection::originals()], scanner: None, rotation: Shuffle::default(), opened: HashMap::new() }
    }
}

impl Library {
    pub(crate) const ORIGINALS: &str = "Pip & friends";

    // Like Surprise me, give each collection equal odds. Decode only until
    // one candidate works. Empty, missing and damaged folders can't block startup.
    pub(crate) fn startup<'a>(folders: impl Iterator<Item = &'a Path>, rng: &mut fastrand::Rng) -> Result<Sprite> {
        let mut choices: Vec<_> = folders.map(Some).chain([None]).collect();
        rng.shuffle(&mut choices);
        for folder in choices {
            let Some(root) = folder else { break };
            if let Ok(mut paths) = Index::files(root, &|| false, |_, _| {}) {
                rng.shuffle(&mut paths);
                let label = root.file_name().unwrap_or(root.as_os_str()).to_string_lossy();
                if let Some(sprite) = paths.into_iter().find_map(|path| Sprite::load_from_collection(&path, &label).ok()) {
                    return Ok(sprite);
                }
            }
        }
        rng.choice(Original::ALL).unwrap().load()
    }

    // Files invited directly can come back during this session. A collection
    // invitation instead follows the current index, including Refresh and Forget.
    pub(crate) fn remember(&mut self, sprites: &[Sprite]) {
        for sprite in sprites {
            if sprite.collection().is_none()
                && let (Some(hash), Some(sprites::Source::File(path))) = (sprite.fingerprint(), sprite.source())
            {
                self.opened.insert(hash, path.clone());
            }
        }
    }

    pub(crate) fn visitor(&self, hash: Fingerprint) -> Option<&Path> {
        for group in &self.collections {
            if let Some(entry) = group.entries().iter().find(|entry| entry.fingerprint == Some(hash))
                && let Pack::File(path) = &entry.pack
            {
                return Some(path);
            }
        }
        self.opened.get(&hash).map(PathBuf::as_path)
    }

    pub(crate) fn label(&self, folder: Option<&Path>) -> String {
        let Some(folder) = folder else { return Self::ORIGINALS.into() };
        let name = folder.file_name().unwrap_or(folder.as_os_str()).to_string_lossy();
        let repeated =
            name.eq_ignore_ascii_case(Self::ORIGINALS) || self.folders().any(|p| p != folder && p.file_name() == folder.file_name());
        if !repeated {
            return name.into_owned();
        }
        let parent = folder.parent().and_then(Path::file_name);
        if let Some(parent) = parent
            && !self.folders().any(|p| p != folder && p.ends_with(Path::new(parent).join(name.as_ref())))
        {
            return format!("{} / {name}", parent.to_string_lossy());
        }
        folder.display().to_string()
    }

    pub(crate) fn collections(&self) -> &[Collection] {
        &self.collections
    }

    pub(crate) fn folders(&self) -> impl Iterator<Item = &Path> {
        self.collections.iter().filter_map(|c| c.folder.as_deref())
    }

    fn path_key(path: &Path) -> PathBuf {
        let text = path.to_string_lossy();
        PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text).to_lowercase())
    }

    pub(crate) fn nearest_folder(&self, file: &Path) -> Option<&Path> {
        let file = Self::path_key(file);
        self.collections
            .iter()
            .filter_map(|collection| {
                let folder = collection.folder.as_deref()?;
                let root = match collection.index() {
                    Some(Ok(index)) => index.canonical_root.as_deref().unwrap_or(folder),
                    _ => folder,
                };
                file.starts_with(Self::path_key(root)).then_some(folder)
            })
            .max_by_key(|folder| folder.components().count())
    }

    pub(crate) fn add(&mut self, folder: PathBuf) -> Result<usize> {
        let key = Self::path_key(&folder);
        if let Some(id) = self.collections.iter().position(|c| c.folder.as_deref().is_some_and(|p| Self::path_key(p) == key)) {
            return Ok(id);
        }
        let collection = self.scan(folder)?;
        self.collections.push(collection);
        Ok(self.collections.len() - 1)
    }

    pub(crate) fn forget(&mut self, id: usize) {
        if self.collections.get(id).is_some_and(|c| c.folder.is_some()) {
            self.collections.remove(id);
            self.rotation = Shuffle::default();
        }
    }

    pub(crate) fn refresh(&mut self, id: usize) -> Result<()> {
        if let Some(folder) = self.collections.get(id).and_then(|c| c.folder.clone()) {
            self.collections[id] = self.scan(folder)?;
            self.rotation.remaining.clear();
        }
        Ok(())
    }

    // A single lazy worker bounds concurrent image decoding across all folders.
    // Forgetting or refreshing a folder retires its queued or active scan.
    fn scan(&mut self, folder: PathBuf) -> Result<Collection> {
        let scanner = if let Some(scanner) = &self.scanner {
            scanner
        } else {
            self.scanner.insert(Worker::start("sprite collections", |root: PathBuf, cancelled| Index::read(&root, cancelled))?)
        };
        let index = scanner.submit(folder.clone())?;
        Ok(Collection { folder: Some(folder), index, shuffle: Shuffle::default() })
    }

    pub(crate) fn select(&mut self, pick: Pick) -> Result<Pack> {
        let (collection, entry) = match pick {
            Pick::Named { collection, entry } => (collection, Some(entry)),
            Pick::SurpriseFrom(id) => (id, None),
            Pick::Surprise => {
                // Give every ready collection a turn, regardless of its size.
                let ready = self.collections.iter().enumerate().filter(|(_, c)| !c.entries().is_empty()).map(|(i, _)| i);
                let id = self.rotation.next(ready).context("No collections available")?;
                (id, None)
            }
        };
        let group = self.collections.get_mut(collection).context("Unknown collection")?;
        let entry = entry.or_else(|| group.shuffle.next(0..group.entries().len())).context("No sprites available")?;
        let pack = group.entries().get(entry).context("Unknown character")?.pack.clone();
        // Snapshot the selected collection before the asynchronous load. Another
        // folder can contain the same path, or be forgotten before the pack arrives.
        Ok(match pack {
            Pack::File(path) => Pack::Collected(path, self.label(self.collections[collection].folder.as_deref())),
            other => other,
        })
    }
}

#[derive(Default)]
struct Shuffle {
    remaining: Vec<usize>,
    last: Option<usize>,
}

impl Shuffle {
    // A full round visits every character. Even across rounds, avoid two
    // visits in a row from the same character when there is a choice.
    fn next(&mut self, choices: impl Iterator<Item = usize>) -> Option<usize> {
        if self.remaining.is_empty() {
            self.remaining.extend(choices);
            let count = self.remaining.len();
            fastrand::shuffle(&mut self.remaining);
            if count > 1 && self.remaining.last() == self.last.as_ref() {
                self.remaining.swap(0, count - 1);
            }
        }
        self.last = self.remaining.pop();
        self.last
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn pack(path: &Path) {
        let parent = path.parent().unwrap();
        fs::create_dir_all(parent).unwrap();
        fs::write(parent.join("lights.png"), include_bytes!("../examples/lights.png")).unwrap();
        fs::write(path, include_bytes!("../examples/wisp.spr")).unwrap();
    }

    #[test]
    fn startup_includes_saved_folders_before_their_indexes_are_ready() {
        let home = tempfile::tempdir().unwrap();
        let good = home.path().join("Classic");
        let missing = home.path().join("Gone");
        let broken = home.path().join("Broken");
        fs::create_dir(&broken).unwrap();
        fs::write(broken.join("Invalid.spr"), b"{").unwrap();
        pack(&broken.join("Effect.spi"));
        pack(&good.join("Forest/Owl.spr"));
        let mut rng = fastrand::Rng::with_seed(7);
        let mut originals = HashSet::new();
        let mut visitors = 0;
        for _ in 0..64 {
            let sprite = Library::startup([missing.as_path(), &broken, &good].into_iter(), &mut rng).unwrap();
            match sprite.source().unwrap() {
                sprites::Source::Original(o) => {
                    originals.insert(*o);
                }
                sprites::Source::File(path) => {
                    assert!(path.ends_with("Forest/Owl.spr"));
                    assert_eq!(sprite.collection(), Some("Classic"));
                    visitors += 1;
                }
                _ => panic!("unexpected startup effect"),
            }
        }
        assert!(originals.len() > 1 && visitors > 0);
    }

    #[test]
    fn custom_matches_follow_folder_refresh_forget_and_direct_opens() {
        let home = tempfile::tempdir().unwrap();
        let file = home.path().join("Owl.spr");
        pack(&file);
        let other = Sprite::load("examples/wisp.spr").unwrap();
        let hash = other.fingerprint().unwrap();
        let mut library = Library::default();
        assert_eq!(library.visitor(hash), None);
        let id = library.add(home.path().to_owned()).unwrap();
        library.collections[id].wait_for_index();
        assert_eq!(library.visitor(hash), Some(file.as_path()));
        let selected = library.select(Pick::SurpriseFrom(id)).unwrap().load().unwrap();
        library.remember(&[selected]);
        let sheet = home.path().join("lights.png");
        let mut image = image::open(&sheet).unwrap().into_rgba8();
        image.get_pixel_mut(0, 0)[0] ^= 1;
        image.save(&sheet).unwrap();
        let changed = Sprite::load(&file).unwrap();
        let changed_hash = changed.fingerprint().unwrap();
        assert_ne!(hash, changed_hash);
        library.refresh(id).unwrap();
        library.collections[id].wait_for_index();
        assert_eq!(library.visitor(hash), None);
        assert_eq!(library.visitor(changed_hash), Some(file.as_path()));
        library.forget(id);
        assert_eq!(library.visitor(changed_hash), None);
        library.remember(&[changed]);
        assert_eq!(library.visitor(changed_hash), Some(file.canonicalize().unwrap().as_path()));
    }

    #[test]
    fn a_custom_match_includes_spawned_definitions() {
        let home = tempfile::tempdir().unwrap();
        for name in ["glint.spr", "lights.png", "wish.spi"] {
            fs::copy(Path::new("examples").join(name), home.path().join(name)).unwrap();
        }
        let file = home.path().join("glint.spr");
        let hash = Sprite::load(&file).unwrap().fingerprint().unwrap();
        let child = home.path().join("wish.spi");
        let revised = fs::read_to_string(&child).unwrap().replace("heart", "changed");
        fs::write(child, revised).unwrap();
        assert_ne!(Sprite::load(file).unwrap().fingerprint(), Some(hash));
    }

    #[test]
    fn nested_packs_sort_by_name_and_keep_their_own_paths_and_dependencies() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path();
        let east = root.join("East/Wisp.SPR");
        let west = root.join("West/wisp.spr");
        pack(&west);
        pack(&east);
        pack(&root.join("Glade & friends/森/Amber.spr"));
        fs::write(root.join("bad.spr"), b"{").unwrap();
        fs::write(root.join("missing.spr"), include_bytes!("../examples/wisp.spr")).unwrap();
        fs::write(root.join("East/child.spi"), include_bytes!("../examples/wisp.spr")).unwrap();
        fs::write(root.join("West/missing-child.spr"), include_bytes!("../examples/glint.spr")).unwrap();
        let index = Index::read(root, || false).unwrap();
        let names: Vec<_> = index.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["Amber", "Wisp  (East)", "wisp  (West)"]);
        assert_eq!(index.entries[1].pack, Pack::File(east));
        assert_eq!(index.entries[2].pack, Pack::File(west));
        assert_eq!(index.skipped.len(), 3);
        assert!(index.skipped.iter().any(|name| name == "bad.spr  (invalid sprite)"));
        assert!(index.skipped.iter().any(|name| name == "missing.spr  (missing file)"));
    }

    #[test]
    fn refreshing_sees_repairs_and_removals_and_never_keeps_old_art() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path();
        let path = root.join("Wisp.spr");
        let read = || Index::read(root, || false).unwrap();
        assert!(read().entries.is_empty());
        pack(&path);
        let before = read();
        fs::remove_file(root.join("lights.png")).unwrap();
        assert_eq!(read().skipped.len(), 1);
        assert!(before.entries[0].pack.load().is_err());
        pack(&path);
        assert_eq!(read().entries.len(), 1);
        fs::remove_file(&path).unwrap();
        assert!(read().entries.is_empty());
        assert!(Index::read(&root.join("gone"), || false).is_err());
        assert!(Index::read(root, || true).is_err());
    }

    #[test]
    fn a_repaired_dependency_and_a_returning_folder_rejoin_the_live_library() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join("Garden");
        let other = root.join("Neighbors/Blue.spr");
        pack(&other);
        let source = other.canonicalize().unwrap();
        let path = root.join("Star.spr");
        let sheet = root.join("lights.png");
        fs::write(&path, include_bytes!("../examples/glint.spr")).unwrap();
        fs::write(&sheet, include_bytes!("../examples/lights.png")).unwrap();
        let mut library = Library::default();
        library.add(root.clone()).unwrap();
        let scanned = |library: &Library| {
            let index = library.collections[1].wait_for_index();
            (index.entries.len(), index.skipped.len())
        };
        assert_eq!(scanned(&library), (1, 1));
        let neighbor = library.select(Pick::SurpriseFrom(1)).unwrap().load().unwrap();
        fs::write(root.join("wish.spi"), include_bytes!("../examples/wish.spi")).unwrap();
        fs::write(&sheet, b"broken sheet").unwrap();
        library.refresh(1).unwrap();
        assert_eq!(scanned(&library), (1, 1));
        fs::write(&sheet, include_bytes!("../examples/lights.png")).unwrap();
        library.refresh(1).unwrap();
        assert_eq!(scanned(&library), (2, 0));

        let away = home.path().join("Away");
        fs::rename(&root, &away).unwrap();
        assert_eq!(library.nearest_folder(&source), Some(root.as_path()));
        library.refresh(1).unwrap();
        assert!(library.collections[1].index.wait().is_err());
        assert!(library.select(Pick::SurpriseFrom(1)).is_err());
        assert!(neighbor.play(sprites::State::Default).sample(std::time::Duration::ZERO).is_some());
        assert!(library.select(Pick::SurpriseFrom(0)).unwrap().load().is_ok());
        fs::rename(away, root).unwrap();
        library.refresh(1).unwrap();
        assert_eq!(scanned(&library), (2, 0));
    }

    #[test]
    fn surprise_visits_each_pack_before_repeating_even_between_rounds() {
        for count in 0..=5 {
            let mut shuffle = Shuffle::default();
            if count == 0 {
                assert_eq!(shuffle.next(0..count), None);
                continue;
            }
            let mut previous = None;
            for _ in 0..12 {
                let mut seen = HashSet::new();
                for _ in 0..count {
                    let choice = shuffle.next(0..count).unwrap();
                    assert!(count == 1 || previous != Some(choice));
                    assert!(seen.insert(choice));
                    previous = Some(choice);
                }
            }
        }
    }

    #[test]
    fn every_collection_gets_a_turn_and_pip_is_always_available() {
        let home = tempfile::tempdir().unwrap();
        let east = home.path().join("East/Classic");
        let west = home.path().join("West/Classic");
        let mut library = Library::default();
        let built_ins: HashSet<_> = library.collections()[0].entries().iter().map(|e| e.pack.clone()).collect();
        let large_count = built_ins.len() + 3;
        pack(&east.join("Fox.spr"));
        for i in 0..large_count {
            pack(&west.join(format!("Fox {i}.spr")));
        }
        let pip = Pick::Named { collection: 0, entry: 1 };
        assert_eq!(library.select(pip).unwrap(), Pack::PIP);
        library.add(east.clone()).unwrap();
        library.add(east.with_file_name("classic")).unwrap();
        library.add(west.clone()).unwrap();
        library.add(home.path().join("Gone")).unwrap();
        let empty = home.path().join("Empty");
        fs::create_dir(&empty).unwrap();
        library.add(empty).unwrap();
        assert_eq!(library.folders().count(), 4);
        assert_eq!(library.collections[1].wait_for_index().entries.len(), 1);
        assert_eq!(library.collections[2].wait_for_index().entries.len(), large_count);
        assert!(library.collections[3].index.wait().is_err());
        assert!(library.collections[4].wait_for_index().entries.is_empty());
        assert!(library.select(Pick::SurpriseFrom(3)).is_err());
        assert!(library.select(Pick::SurpriseFrom(4)).is_err());
        let mut originals = HashSet::new();
        let mut large = HashSet::new();
        for _ in 0..large_count {
            let mut groups = HashSet::new();
            for _ in 0..3 {
                let pack = library.select(Pick::Surprise).unwrap();
                pack.load().unwrap();
                match pack {
                    Pack::Collected(path, label) if path.starts_with(&east) => {
                        assert_eq!(label, "East / Classic");
                        assert!(groups.insert(1));
                    }
                    Pack::Collected(path, label) => {
                        assert_eq!(label, "West / Classic");
                        assert!(groups.insert(2));
                        assert!(large.insert(Pack::Collected(path, label)));
                    }
                    original => {
                        assert!(groups.insert(0));
                        originals.insert(original);
                    }
                }
            }
        }
        assert_eq!(originals, built_ins);
        let picks: HashSet<_> = (0..large_count).map(|_| library.select(Pick::SurpriseFrom(2)).unwrap()).collect();
        assert_eq!(picks, large);
        library.select(Pick::Surprise).unwrap();
        library.forget(1);
        library.forget(0);
        library.refresh(1).unwrap();
        assert_eq!(library.collections[1].wait_for_index().entries.len(), large_count);
        assert_eq!(library.select(pip).unwrap(), Pack::PIP);
        assert!(east.exists());
        let selected = library.select(Pick::Named { collection: 1, entry: 0 }).unwrap();
        library.forget(1);
        assert_eq!(selected.load().unwrap().collection(), Some("Classic"));
        assert!(matches!(selected, Pack::Collected(p, _) if p.starts_with(&west)));
    }

    #[test]
    fn local_collection() {
        let Some(root) = crate::test_support::local_path("SPRITES_CORPUS") else { return };
        let index = Index::read(&root, || false).unwrap();
        println!("collection: {} playable, {} skipped", index.entries.len(), index.skipped.len());
        assert!(!index.entries.is_empty());
        assert!(index.entries.iter().all(|e| matches!(&e.pack, Pack::File(p) if p.extension().unwrap().eq_ignore_ascii_case("spr"))));
        let unique: HashSet<_> = index.entries.iter().map(|e| e.name.to_lowercase()).collect();
        assert_eq!(unique.len(), index.entries.len());
    }
}
