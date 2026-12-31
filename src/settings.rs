//! Desktop preferences persist independently. A launch can override one without
//! changing what the next session will use.

use sprites::{Gravity, ScreenEdges};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Setting {
    Gravity(Gravity),
    Edges(ScreenEdges),
}

impl Setting {
    // The command line and the settings file share the same vocabulary.
    const OPTIONS: [(&str, &str, Self); 6] = [
        ("gravity", "on", Self::Gravity(Gravity::On)),
        ("gravity", "off", Self::Gravity(Gravity::Off)),
        ("gravity", "mouse", Self::Gravity(Gravity::Mouse)),
        ("edges", "bounce", Self::Edges(ScreenEdges::Bounce)),
        ("edges", "wrap-sides", Self::Edges(ScreenEdges::WrapSides)),
        ("edges", "wrap", Self::Edges(ScreenEdges::Wrap)),
    ];

    pub(crate) fn parse(key: &str, value: &str) -> Option<Self> {
        Self::OPTIONS.iter().find(|(k, v, _)| (*k, *v) == (key, value)).map(|&(_, _, choice)| choice)
    }

    #[cfg(any(windows, test))]
    fn apply(self, scene: &mut sprites::Scene) {
        match self {
            Self::Gravity(gravity) => scene.set_gravity(gravity),
            Self::Edges(edges) => scene.set_screen_edges(edges),
        }
    }
}

#[cfg(any(windows, test))]
pub(crate) use file::Preferences;

#[cfg(any(windows, test))]
mod file {
    use super::Setting;
    use anyhow::{Context, Result};
    use serde_json::{Map, Value};
    use sprites::Scene;
    use std::fs::{self, File};
    use std::io::ErrorKind;
    use std::path::{Path, PathBuf};
    use tempfile::NamedTempFile;

    pub(crate) struct Preferences {
        path: Option<PathBuf>,
        saved: Map<String, Value>,
    }

    impl Preferences {
        #[cfg(windows)]
        pub(crate) fn local_path() -> Option<PathBuf> {
            // An unattended launch test must never read or update a real library.
            if cfg!(test) {
                return None;
            }
            std::env::var_os("LOCALAPPDATA").map(PathBuf::from).filter(|dir| dir.is_absolute()).map(|dir| dir.join("Sprites/settings.json"))
        }

        fn read(path: &Path) -> Result<Map<String, Value>> {
            match File::open(path) {
                Ok(file) => Ok(serde_json::from_reader(file)?),
                Err(error) if error.kind() == ErrorKind::NotFound => Ok(Map::new()),
                Err(error) => Err(error.into()),
            }
        }

        // Setup uses the same settings and atomic writer as the app, without
        // creating a desktop or connecting. Never replace an unreadable file.
        pub(crate) fn setup_network(path: PathBuf, choice: Option<bool>) -> Result<Option<bool>> {
            let saved = Self::read(&path)?;
            let mut prefs = Self { path: Some(path), saved };
            if let Some(enabled) = choice
                && prefs.online() != choice
            {
                prefs.set_online(enabled)?;
            }
            Ok(prefs.online())
        }

        pub(crate) fn open(path: Option<PathBuf>) -> Self {
            let saved = path
                .as_deref()
                .map(Self::read)
                .transpose()
                .unwrap_or_else(|error| {
                    eprintln!("Ignoring unreadable Sprites settings: {error}");
                    None
                })
                .unwrap_or_default();
            Self { path, saved }
        }

        pub(crate) fn load(path: Option<PathBuf>, scene: &mut Scene, overrides: &[Setting]) -> Self {
            let prefs = Self::open(path);
            let saved = &prefs.saved;
            let choices = saved.iter().filter_map(|(key, value)| Setting::parse(key, value.as_str()?));
            for choice in choices.chain(overrides.iter().copied()) {
                choice.apply(scene);
            }
            if let Some(enabled) = saved.get("autoMove").and_then(Value::as_bool) {
                scene.set_auto_move(enabled);
            }
            if let Some(limit) = saved.get("spriteLimit").and_then(Value::as_u64)
                && (1..=Scene::MAX_CHARACTERS as u64).contains(&limit)
            {
                scene.set_sprite_limit(limit as usize);
            }
            prefs
        }

        pub(crate) fn change(&mut self, scene: &mut Scene, choice: Setting) -> Result<()> {
            choice.apply(scene);
            let (key, value, _) = Setting::OPTIONS.into_iter().find(|&(_, _, setting)| setting == choice).unwrap();
            self.save(key, value)
        }

        pub(crate) fn online(&self) -> Option<bool> {
            self.saved.get("online").map(|value| value.as_bool().unwrap_or(false))
        }

        pub(crate) fn set_online(&mut self, enabled: bool) -> Result<()> {
            self.save("online", enabled)
        }

        pub(crate) fn set_auto_move(&mut self, enabled: bool) -> Result<()> {
            self.save("autoMove", enabled)
        }

        pub(crate) fn always_on_top(&self) -> bool {
            self.saved.get("alwaysOnTop").and_then(Value::as_bool).unwrap_or(true)
        }

        pub(crate) fn set_always_on_top(&mut self, enabled: bool) -> Result<()> {
            self.save("alwaysOnTop", enabled)
        }

        pub(crate) fn shadows(&self) -> bool {
            self.saved.get("shadows").and_then(Value::as_bool).unwrap_or(true)
        }

        pub(crate) fn set_shadows(&mut self, enabled: bool) -> Result<()> {
            self.save("shadows", enabled)
        }

        pub(crate) fn set_sprite_limit(&mut self, limit: usize) -> Result<()> {
            self.save("spriteLimit", limit)
        }

        pub(crate) fn folders(&self) -> impl Iterator<Item = &Path> {
            self.saved
                .get("collections")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(Path::new)
                .filter(|path| path.is_absolute())
        }

        pub(crate) fn set_folders<'a>(&mut self, folders: impl Iterator<Item = &'a Path>) -> Result<()> {
            self.save("collections", serde_json::to_value(folders.collect::<Vec<_>>())?)
        }

        fn save(&mut self, key: &str, value: impl Into<Value>) -> Result<()> {
            self.saved.insert(key.to_owned(), value.into());
            let path = self.path.as_ref().context("No local settings directory is available")?;
            let directory = path.parent().context("Invalid settings path")?;
            fs::create_dir_all(directory)?;
            // Publish only a complete file, even if the process exits during a write.
            let mut temp = NamedTempFile::new_in(directory)?;
            serde_json::to_writer_pretty(&mut temp, &self.saved)?;
            temp.persist(path)?;
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sprites::{Desktop, Scene};
    use std::fs;

    fn scene() -> Scene {
        Scene::new(Desktop::new([[0, 0, 640, 480]]).unwrap())
    }

    #[test]
    fn only_the_collection_list_is_used_and_launch_overrides_stay_temporary() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("settings.json");
        let folder = home.path().join("Foxes & 星");
        fs::create_dir(&folder).unwrap();
        let other = home.path().join("Classic");
        let saved = serde_json::json!({"collection": folder, "gravity":"off"}).to_string();
        fs::write(&path, &saved).unwrap();
        let mut first = scene();
        let mut prefs = Preferences::load(Some(path.clone()), &mut first, &[]);
        assert_eq!(prefs.folders().count(), 0);
        assert_eq!(fs::read_to_string(&path).unwrap(), saved);
        prefs.set_folders([folder.as_path(), &other].into_iter()).unwrap();
        let mut next = scene();
        let mut prefs = Preferences::load(Some(path.clone()), &mut next, &[Setting::Gravity(Gravity::Mouse)]);
        assert_eq!(prefs.folders().collect::<Vec<_>>(), [folder.as_path(), &other]);
        prefs.set_folders([other.as_path()].into_iter()).unwrap();
        assert!(folder.exists());
        let mut world = scene();
        let prefs = Preferences::load(Some(path), &mut world, &[]);
        assert_eq!(world.gravity(), Gravity::Off);
        assert_eq!(prefs.folders().collect::<Vec<_>>(), [other.as_path()]);
    }

    #[test]
    fn desktop_choices_survive_relaunch_without_saving_a_gravity_override() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("settings.json");
        let mut first = scene();
        let mut prefs = Preferences::load(Some(path.clone()), &mut first, &[Setting::Gravity(Gravity::Mouse)]);
        assert!(prefs.always_on_top() && prefs.shadows() && first.auto_move());
        prefs.set_shadows(false).unwrap();
        prefs.set_auto_move(false).unwrap();
        prefs.set_always_on_top(false).unwrap();
        prefs.set_sprite_limit(3).unwrap();
        let mut next = scene();
        let mut prefs = Preferences::load(Some(path.clone()), &mut next, &[]);
        assert!(!prefs.always_on_top() && !next.auto_move());
        assert_eq!(next.gravity(), Gravity::On);
        assert!(next.can_add(3) && !next.can_add(4));
        prefs.set_auto_move(true).unwrap();
        let mut last = scene();
        let prefs = Preferences::load(Some(path), &mut last, &[]);
        assert!(last.auto_move() && !prefs.always_on_top() && !prefs.shadows());
        assert_eq!(last.sprite_limit(), 3);
    }

    #[test]
    fn setup_and_the_app_share_one_network_choice() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("Sprites/settings.json");
        assert_eq!(Preferences::setup_network(path.clone(), None).unwrap(), None);
        assert_eq!(Preferences::load(Some(path.clone()), &mut scene(), &[]).online(), None);
        assert!(!path.exists());

        Preferences::setup_network(path.clone(), Some(true)).unwrap();
        let mut prefs = Preferences::load(Some(path.clone()), &mut scene(), &[]);
        assert_eq!(prefs.online(), Some(true));
        prefs.set_online(false).unwrap();
        prefs.set_always_on_top(false).unwrap();
        assert_eq!(Preferences::setup_network(path.clone(), None).unwrap(), Some(false));
        Preferences::setup_network(path.clone(), Some(true)).unwrap();
        let prefs = Preferences::load(Some(path), &mut scene(), &[]);
        assert!(prefs.online().unwrap() && !prefs.always_on_top());
    }

    #[test]
    fn unreadable_settings_do_not_connect_or_get_replaced_by_setup() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("settings.json");
        fs::write(&path, "{").unwrap();
        assert_eq!(Preferences::load(Some(path.clone()), &mut scene(), &[]).online(), None);
        assert!(Preferences::setup_network(path.clone(), Some(true)).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "{");
        fs::write(&path, r#"{"online":"true"}"#).unwrap();
        assert_eq!(Preferences::load(Some(path), &mut scene(), &[]).online(), Some(false));
    }

    #[test]
    fn the_default_limit_leaves_room_for_a_full_cast_and_respects_saved_limits() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("settings.json");
        let mut world = scene();
        let mut prefs = Preferences::load(Some(path.clone()), &mut world, &[]);
        assert_eq!(world.sprite_limit(), 1024);
        for limit in [1, 128, 513, 1024] {
            prefs.set_sprite_limit(limit).unwrap();
            let mut restored = scene();
            Preferences::load(Some(path.clone()), &mut restored, &[]);
            assert_eq!(restored.sprite_limit(), limit);
        }
    }

    #[test]
    fn malformed_desktop_preferences_never_lock_the_user_out() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("settings.json");
        for limit in ["0", "-1", "1.5", "1025", "true", "null"] {
            fs::write(&path, format!(r#"{{"autoMove":0,"spriteLimit":{limit},"alwaysOnTop":"off","gravity":"off"}}"#)).unwrap();
            let mut world = scene();
            let prefs = Preferences::load(Some(path.clone()), &mut world, &[]);
            assert!(prefs.always_on_top() && world.auto_move());
            assert!(world.can_add(Scene::MAX_CHARACTERS));
            assert_eq!(world.gravity(), Gravity::Off);
        }
    }

    #[test]
    fn explicit_flags_override_only_this_launch_even_when_the_other_choice_is_saved() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("Sprites/settings.json");
        let mut first = scene();
        let mut prefs = Preferences::load(Some(path.clone()), &mut first, &[]);
        assert!(!path.exists());
        prefs.change(&mut first, Setting::Gravity(Gravity::Off)).unwrap();
        prefs.change(&mut first, Setting::Edges(ScreenEdges::Wrap)).unwrap();
        let mut second = scene();
        let overrides = [Setting::parse("gravity", "mouse").unwrap()];
        let mut prefs = Preferences::load(Some(path.clone()), &mut second, &overrides);
        assert_eq!((second.gravity(), second.screen_edges()), (Gravity::Mouse, ScreenEdges::Wrap));
        prefs.change(&mut second, Setting::Edges(ScreenEdges::WrapSides)).unwrap();
        let mut third = scene();
        Preferences::load(Some(path), &mut third, &[]);
        assert_eq!((third.gravity(), third.screen_edges()), (Gravity::Off, ScreenEdges::WrapSides));
    }

    #[test]
    fn recover_bad_settings_independently_and_keep_unknown_keys() {
        let home = tempfile::tempdir().unwrap();
        let file = home.path().join("settings.json");
        for (source, gravity) in [
            ("{", Gravity::On),
            (r#"{"gravity":"moon","edges":true,"collections":[42,"relative"]}"#, Gravity::On),
            (r#"{"gravity":"mouse","edges":"unknown","new":10}"#, Gravity::Mouse),
        ] {
            fs::write(&file, source).unwrap();
            let mut world = scene();
            let mut prefs = Preferences::load(Some(file.clone()), &mut world, &[]);
            assert_eq!(prefs.folders().count(), 0);
            assert_eq!((world.gravity(), world.screen_edges()), (gravity, ScreenEdges::Bounce));
            assert_eq!(fs::read_to_string(&file).unwrap(), source);
            prefs.change(&mut world, Setting::Edges(ScreenEdges::Wrap)).unwrap();
        }
        let saved: serde_json::Value = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
        assert_eq!(saved["new"], 10);
        assert_eq!(saved["edges"], "wrap");
    }

    #[test]
    fn unwritable_settings_do_not_disable_the_controls() {
        let mut world = scene();
        let mut prefs = Preferences::load(None, &mut world, &[]);
        assert!(prefs.change(&mut world, Setting::Gravity(Gravity::Off)).is_err());
        assert_eq!(world.gravity(), Gravity::Off);
    }
}
