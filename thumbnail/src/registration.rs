//! Explicit maintenance for the current user. The COM server never self-registers.

use crate::CLSID;
use anyhow::{Context, Result, ensure};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_UNSUPPORTED_TYPE};
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Shell::{IExtractImage, SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify, SHDeleteEmptyKeyW};
use windows::core::{HSTRING, Interface};

const PROG_ID: &str = "Caustik.Sprites.Pack";
const APPLICATIONS: &str = r"Software\RegisteredApplications";
const PROVIDER: &str = "sprites_thumbnails.dll";
const DESKTOP: &str = "sprites.exe";

#[derive(PartialEq)]
enum State {
    Absent,
    Ours,
    Other,
}

struct Value {
    key: String,
    name: HSTRING,
    data: HSTRING,
}

impl Value {
    fn text(key: impl Into<String>, name: &str, data: impl Into<HSTRING>) -> Self {
        Self { key: key.into(), name: name.into(), data: data.into() }
    }

    fn class(key: impl AsRef<str>, name: &str, data: impl Into<HSTRING>) -> Self {
        Self::text(format!(r"Software\Classes\{}", key.as_ref()), name, data)
    }

    fn state(&self, root: HKEY) -> Result<State> {
        let mut buf = vec![0u16; self.data.len() + 1];
        let mut len = (buf.len() * 2) as u32;
        let status = unsafe {
            RegGetValueW(
                root,
                &HSTRING::from(&self.key),
                &self.name,
                RRF_RT_REG_SZ | RRF_NOEXPAND,
                None,
                Some(buf.as_mut_ptr().cast()),
                Some(&mut len),
            )
        };
        match status {
            ERROR_FILE_NOT_FOUND => Ok(State::Absent),
            ERROR_MORE_DATA | ERROR_UNSUPPORTED_TYPE => Ok(State::Other),
            _ => {
                status.ok()?;
                Ok(if len as usize == buf.len() * 2 && buf[..buf.len() - 1] == self.data[..] { State::Ours } else { State::Other })
            }
        }
    }

    fn write(&self, root: HKEY) -> Result<()> {
        let key = HSTRING::from(&self.key);
        let size = ((self.data.len() + 1) * 2) as u32;
        unsafe { RegSetKeyValueW(root, &key, &self.name, REG_SZ.0, Some(self.data.as_ptr().cast()), size).ok()? };
        Ok(())
    }

    fn remove(&self, root: HKEY) -> Result<()> {
        if self.state(root)? != State::Ours {
            return Ok(());
        }
        unsafe { RegDeleteKeyValueW(root, &HSTRING::from(&self.key), &self.name).ok()? };
        // Prune only the app's private class and COM server. Shared containers stay in place.
        let mut path = self.key.as_str();
        let class = format!(r"Software\Classes\{PROG_ID}");
        while path != APPLICATIONS && unsafe { SHDeleteEmptyKeyW(root, &HSTRING::from(path)) }.is_ok() {
            let Some((parent, leaf)) = path.rsplit_once('\\') else { break };
            if leaf != "InprocServer32" && !parent.starts_with(&class) {
                break;
            }
            path = parent;
        }
        Ok(())
    }
}

// The first value identifies the owning binary. Publish the handler last
// and remove it first so Windows never sees a half-written command.
struct Registration {
    values: Vec<Value>,
}

impl Registration {
    fn previews(dll: &Path, handlers: &[Handler]) -> Self {
        let server = format!(r"CLSID\{{{CLSID:?}}}\InprocServer32");
        let mut values = vec![Value::class(&server, "", dll.as_os_str()), Value::class(server, "ThreadingModel", "Apartment")];
        for handler in handlers {
            values.extend(handler.entries());
        }
        Self { values }
    }

    fn open_with(exe: &Path) -> Self {
        let mut command = OsString::from("\"");
        command.push(exe);
        command.push(r#"" --open "%1""#);
        let verb = format!(r"{PROG_ID}\shell\open");
        // An OpenWithProgids entry alone can turn an unassigned format into a
        // default. Publish capabilities instead, without writing either extension.
        let app = format!(r"{PROG_ID}\Application");
        let types = format!(r"{app}\FileAssociations");
        Self {
            values: vec![
                Value::class(format!(r"{verb}\command"), "", command.as_os_str()),
                Value::class(verb, "MultiSelectModel", "Player"),
                Value::class(PROG_ID, "", "Sprite pack"),
                // The application icon belongs to the executable. Let the Shell
                // request each pack's icon and omit its app badge on thumbnails.
                Value::class(PROG_ID, "TypeOverlay", ""),
                Value::class(format!(r"{PROG_ID}\DefaultIcon"), "", "%1"),
                Value::class(&app, "ApplicationName", "Sprites"),
                Value::class(&app, "ApplicationDescription", "Invite animated characters onto your desktop."),
                Value::class(&types, ".spr", PROG_ID),
                Value::class(types, ".spi", PROG_ID),
                Value::text(APPLICATIONS, "Sprites", format!(r"Software\Classes\{app}")),
            ],
        }
    }

    fn installed(&self, root: HKEY) -> Result<bool> {
        for value in &self.values {
            if value.state(root)? != State::Ours {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn install(&self, root: HKEY) -> Result<()> {
        let mut pending = Vec::new();
        for value in &self.values {
            let state = value.state(root)?;
            let conflict = state == State::Other || (root == HKEY_CURRENT_USER && value.state(HKEY_LOCAL_MACHINE)? == State::Other);
            ensure!(!conflict, "An existing registration owns {}", value.key);
            if state == State::Absent {
                pending.push(value);
            }
        }
        for (i, value) in pending.iter().enumerate() {
            if let Err(error) = value.write(root) {
                for added in pending[..i].iter().rev() {
                    added.remove(root)?;
                }
                return Err(error);
            }
        }
        Ok(())
    }

    fn uninstall(&self, root: HKEY) -> Result<()> {
        self.remove(root, &self.values)
    }

    fn remove(&self, root: HKEY, entries: &[Value]) -> Result<()> {
        let owner = &self.values[0];
        match owner.state(root)? {
            State::Absent => return Ok(()),
            State::Other => anyhow::bail!("A different registration owns {}", owner.key),
            State::Ours => {}
        }
        for value in entries.iter().rev() {
            value.remove(root)?;
        }
        Ok(())
    }
}

fn sibling(name: &str) -> Result<PathBuf> {
    Ok(std::env::current_exe()?.with_file_name(name))
}

fn apply(name: &str, install: bool, plan: impl FnOnce(&Path) -> Registration) -> Result<()> {
    let path = sibling(name)?;
    if install {
        ensure!(sprites_windows::inspect(&path)?.is_file(), "Expected a local {name} beside sprites-shell");
        plan(&path).install(HKEY_CURRENT_USER)?;
    } else {
        // The file may already be gone. The recorded path must still match.
        plan(&path).uninstall(HKEY_CURRENT_USER)?;
    }
    notify();
    Ok(())
}

fn notify() {
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
}

/// Offer the local application without choosing the user's default or installing a DLL.
pub fn open_with(install: bool) -> Result<()> {
    apply(DESKTOP, install, Registration::open_with)
}

/// Check both Open With entries and the command for this copy.
pub fn open_with_installed() -> Result<bool> {
    Registration::open_with(&sibling(DESKTOP)?).installed(HKEY_CURRENT_USER)
}

/// The two Explorer views share one COM server but can be enabled independently.
#[derive(Clone, Copy)]
pub enum Handler {
    /// Native poses in larger views.
    Thumbnails,
    /// Per-file portraits in Details and Small icons.
    Icons,
}

use Handler::{Icons, Thumbnails};

impl Handler {
    fn entries(self) -> Vec<Value> {
        let kind = match self {
            Thumbnails => format!("{{{:?}}}", IExtractImage::IID),
            Icons => "IconHandler".into(),
        };
        let mut types = vec![".spr", ".spi"];
        // Once the user chooses Sprites as the default, Explorer looks for
        // IconHandler on the associated class instead of the extension.
        if matches!(self, Icons) {
            types.push(PROG_ID);
        }
        types.into_iter().map(|name| Value::class(format!(r"{name}\ShellEx\{kind}"), "", format!("{{{CLSID:?}}}"))).collect()
    }

    fn remove(self, root: HKEY, dll: &Path) -> Result<()> {
        let plan = Registration::previews(dll, &[self]);
        let other = match self {
            Thumbnails => Icons,
            Icons => Thumbnails,
        };
        // Even one remaining extension needs the shared DLL registration.
        for value in other.entries() {
            if value.state(root)? == State::Ours {
                return plan.remove(root, &self.entries());
            }
        }
        plan.uninstall(root)
    }

    /// Change only this handler for both file types on the current account.
    pub fn set(self, enabled: bool) -> Result<()> {
        if enabled {
            return apply(PROVIDER, true, |dll| Registration::previews(dll, &[self]));
        }
        self.remove(HKEY_CURRENT_USER, &sibling(PROVIDER)?)?;
        notify();
        Ok(())
    }

    /// Check whether this copy handles both extensions for this view.
    pub fn installed(self) -> Result<bool> {
        Registration::previews(&sibling(PROVIDER)?, &[self]).installed(HKEY_CURRENT_USER)
    }
}

/// Register thumbnails and icons together so a conflict leaves both untouched.
pub fn previews(enabled: bool) -> Result<()> {
    apply(PROVIDER, enabled, |dll| Registration::previews(dll, &[Thumbnails, Icons]))
}

// The desktop command and the shared preview server can belong to different
// builds. An uninstaller has no claim on the other build's registrations.
fn remove_owned(root: HKEY, folder: &Path) -> Result<bool> {
    let mut changed = false;
    for plan in [Registration::previews(&folder.join(PROVIDER), &[Thumbnails, Icons]), Registration::open_with(&folder.join(DESKTOP))] {
        if plan.values[0].state(root)? == State::Ours {
            plan.uninstall(root)?;
            changed = true;
        }
    }
    Ok(changed)
}

/// Remove only the Explorer registrations owned by this installation.
pub fn cleanup() -> Result<()> {
    let exe = std::env::current_exe()?;
    if remove_owned(HKEY_CURRENT_USER, exe.parent().context("Missing installation folder")?)? {
        notify();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // RegLoadAppKey creates an independent, process-private hive in the test folder.
    // No registry overrides, user keys or shell notifications are involved.
    fn isolated(test: impl FnOnce(HKEY, &Path)) {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("private.dat");
        let mut root = HKEY::default();
        unsafe { RegLoadAppKeyW(&HSTRING::from(file.as_os_str()), &mut root, KEY_ALL_ACCESS.0, REG_PROCESS_APPKEY, None).ok().unwrap() };
        let root = unsafe { windows::core::Owned::new(root) };
        test(*root, &dir.path().join("Étoile 星"));
        drop(root);
        dir.close().unwrap();
    }

    #[test]
    fn uninstall_respects_separate_owners_and_partial_registrations() {
        isolated(|root, folder| {
            let other = folder.join("second copy");
            let open = Registration::open_with(&other.join(DESKTOP));
            let previews = Registration::previews(&folder.join(PROVIDER), &[Icons, Thumbnails]);
            let editor = Value::class(".spr", "", "Existing.Editor");
            editor.write(root).unwrap();
            open.install(root).unwrap();
            previews.install(root).unwrap();
            let replacement = Value::class(r".spi\ShellEx\IconHandler", "", "another handler");
            replacement.write(root).unwrap();
            assert!(remove_owned(root, folder).unwrap());
            assert!(!remove_owned(root, folder).unwrap());
            assert!(previews.values.iter().all(|v| v.state(root).unwrap() != State::Ours));
            assert!(open.installed(root).unwrap());
            assert!(remove_owned(root, &other).unwrap());
            assert!(open.values.iter().all(|v| v.state(root).unwrap() == State::Absent));
            assert!(replacement.state(root).unwrap() == State::Ours);
            assert!(editor.state(root).unwrap() == State::Ours);
        });
    }

    #[test]
    fn registration_is_reversible_and_preserves_neighbors() {
        isolated(|root, folder| {
            let dll = folder.join("sprites_thumbnails.dll");
            let plan = Registration::previews(&dll, &[Thumbnails]);
            assert!(!plan.installed(root).unwrap());
            let other = Value::text(&plan.values[2].key, "Other", "keep");
            let default = Value::class(".spr", "", "Existing.Editor");
            let class = plan.values[0].key.rsplit_once('\\').unwrap().0;
            let isolation = Value::text(class, "DisableProcessIsolation", "1");
            other.write(root).unwrap();
            default.write(root).unwrap();
            plan.install(root).unwrap();
            plan.install(root).unwrap();
            assert!(plan.installed(root).unwrap());
            assert!(isolation.state(root).unwrap() == State::Absent);
            plan.uninstall(root).unwrap();
            plan.uninstall(root).unwrap();
            for value in &plan.values {
                assert!(value.state(root).unwrap() == State::Absent);
            }
            assert!(other.state(root).unwrap() == State::Ours);
            assert!(default.state(root).unwrap() == State::Ours);
        });
    }

    #[test]
    fn optional_icons_preserve_existing_handlers_and_open_commands() {
        isolated(|root, folder| {
            let dll = folder.join("sprites_thumbnails.dll");
            let plan = Registration::previews(&dll, &[Thumbnails]);
            let icons = Registration::previews(&dll, &[Thumbnails, Icons]);
            let command = Value::class(r".spr\shell\open\command", "", "editor");
            let other = Value::class(r".spi\ShellEx\IconHandler", "", "someone else");
            let spr = Value::class(r".spr\ShellEx\IconHandler", "", "ignored");
            command.write(root).unwrap();
            other.write(root).unwrap();
            assert!(icons.install(root).is_err());
            assert!(!plan.installed(root).unwrap());
            plan.install(root).unwrap();
            assert!(!icons.installed(root).unwrap());
            assert!(spr.state(root).unwrap() == State::Absent);
            other.remove(root).unwrap();
            icons.install(root).unwrap();
            icons.install(root).unwrap();
            assert!(icons.installed(root).unwrap());
            other.write(root).unwrap();
            icons.uninstall(root).unwrap();
            assert!(spr.state(root).unwrap() == State::Absent);
            assert!(other.state(root).unwrap() == State::Ours);
            assert!(command.state(root).unwrap() == State::Ours);
        });
    }

    #[test]
    fn either_view_can_stand_alone_and_the_last_one_releases_the_server() {
        for (first, second) in [(Icons, Thumbnails), (Thumbnails, Icons)] {
            isolated(|root, folder| {
                let dll = folder.join(PROVIDER);
                let one = Registration::previews(&dll, &[first]);
                let two = Registration::previews(&dll, &[second]);
                let open = Registration::open_with(&folder.join(DESKTOP));
                open.install(root).unwrap();
                one.install(root).unwrap();
                assert!(one.installed(root).unwrap());
                assert!(!two.installed(root).unwrap());
                two.install(root).unwrap();
                assert!(first.remove(root, Path::new(r"C:\other\sprites_thumbnails.dll")).is_err());
                assert!(one.installed(root).unwrap());
                first.remove(root, &dll).unwrap();
                assert!(!one.installed(root).unwrap());
                assert!(two.installed(root).unwrap());
                second.remove(root, &dll).unwrap();
                for value in one.values.iter().chain(&two.values) {
                    assert!(value.state(root).unwrap() == State::Absent);
                }
                assert!(open.installed(root).unwrap());
            });
        }
    }

    #[test]
    fn open_with_preserves_defaults_and_works_independently_of_previews() {
        isolated(|root, folder| {
            let previews = Registration::previews(&folder.join("sprites_thumbnails.dll"), &[Thumbnails, Icons]);
            let exe = folder.join("sprites.exe");
            let plan = Registration::open_with(&exe);
            let neighbors = [
                Value::class(".spr", "", "Existing.Editor"),
                Value::class(r".spi\shell\open\command", "", "viewer"),
                Value::class(r".spr\OpenWithProgids", "Existing.Editor", "editor"),
                Value::text(r"Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\.spr\UserChoice", "ProgId", "Existing.Editor"),
            ];
            for value in &neighbors {
                value.write(root).unwrap();
            }
            plan.install(root).unwrap();
            plan.install(root).unwrap();
            assert!(plan.installed(root).unwrap());
            assert!(!previews.installed(root).unwrap());
            let command = Value::class(r"Caustik.Sprites.Pack\shell\open\command", "", format!(r#""{}" --open "%1""#, exe.display()));
            assert!(command.state(root).unwrap() == State::Ours);
            let app = format!(r"Software\Classes\{PROG_ID}\Application");
            assert!(Value::text(APPLICATIONS, "Sprites", &app).state(root).unwrap() == State::Ours);
            assert!(Value::class(".spi", "", "").state(root).unwrap() == State::Absent);
            assert!(Value::class(PROG_ID, "TypeOverlay", "").state(root).unwrap() == State::Ours);
            assert!(Value::class(format!(r"{PROG_ID}\DefaultIcon"), "", "%1").state(root).unwrap() == State::Ours);
            let icons = Value::class(format!(r"{PROG_ID}\ShellEx\IconHandler"), "", format!("{{{CLSID:?}}}"));
            assert!(icons.state(root).unwrap() == State::Absent);
            previews.install(root).unwrap();
            assert!(icons.state(root).unwrap() == State::Ours);
            for ext in [".spr", ".spi"] {
                assert!(Value::text(format!(r"{app}\FileAssociations"), ext, PROG_ID).state(root).unwrap() == State::Ours);
                assert!(Value::class(format!(r"{ext}\OpenWithProgids"), PROG_ID, "").state(root).unwrap() == State::Absent);
            }
            plan.uninstall(root).unwrap();
            plan.uninstall(root).unwrap();
            assert!(previews.installed(root).unwrap());
            for value in &plan.values {
                assert!(value.state(root).unwrap() == State::Absent);
            }
            for value in &neighbors {
                assert!(value.state(root).unwrap() == State::Ours);
            }
            assert!(icons.state(root).unwrap() == State::Ours);
            previews.uninstall(root).unwrap();
            // The last feature removes the app-specific class.
            let class = HSTRING::from(format!(r"Software\Classes\{PROG_ID}"));
            assert_eq!(unsafe { SHDeleteEmptyKeyW(root, &class) }, ERROR_FILE_NOT_FOUND);
        });
    }

    #[test]
    fn open_with_refuses_conflicts_and_only_removes_its_own_values() {
        isolated(|root, folder| {
            let plan = Registration::open_with(&folder.join("sprites.exe"));
            let other = Value::text(APPLICATIONS, "Sprites", "foreign");
            other.write(root).unwrap();
            assert!(plan.install(root).is_err());
            assert!(plan.values[0].state(root).unwrap() == State::Absent);
            other.remove(root).unwrap();
            plan.install(root).unwrap();
            let moved = Registration::open_with(Path::new(r"C:\other\sprites.exe"));
            assert!(moved.install(root).is_err());
            assert!(moved.uninstall(root).is_err());
            assert!(plan.installed(root).unwrap());
            other.write(root).unwrap();
            plan.uninstall(root).unwrap();
            assert!(other.state(root).unwrap() == State::Ours);
        });
    }

    #[test]
    fn uninstall_leaves_an_existing_empty_shell_extension_container_intact() {
        isolated(|root, folder| {
            let dll = folder.join("sprites_thumbnails.dll");
            let plan = Registration::previews(&dll, &[Thumbnails, Icons]);
            let shared = HSTRING::from(r"Software\Classes\.spr\ShellEx");
            let mut key = HKEY::default();
            unsafe {
                RegCreateKeyW(root, &shared, &mut key).ok().unwrap();
                RegCloseKey(key).ok().unwrap();
            }
            plan.install(root).unwrap();
            plan.uninstall(root).unwrap();
            // Success requires the original key to exist and the handler subkey to be gone.
            unsafe { SHDeleteEmptyKeyW(root, &shared).ok().unwrap() };
        });
    }

    #[test]
    fn conflicting_handlers_are_preserved_before_and_after_installation() {
        isolated(|root, folder| {
            let dll = folder.join("sprites_thumbnails.dll");
            let plan = Registration::previews(&dll, &[Thumbnails]);
            let other = Value::text(&plan.values[3].key, "", "another provider");
            other.write(root).unwrap();
            assert!(plan.install(root).is_err());
            for value in &plan.values[..3] {
                assert!(value.state(root).unwrap() == State::Absent);
            }
            other.remove(root).unwrap();
            plan.install(root).unwrap();
            let moved = Registration::previews(Path::new(r"C:\different\server.dll"), &[Thumbnails]);
            assert!(moved.install(root).is_err());
            assert!(moved.uninstall(root).is_err());
            assert!(plan.installed(root).unwrap());
            other.write(root).unwrap();
            plan.uninstall(root).unwrap();
            assert!(other.state(root).unwrap() == State::Ours);
            assert!(plan.values[2].state(root).unwrap() == State::Absent);
        });
    }
}
