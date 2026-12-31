//! Both native menus read the scene at the instant they open.

use super::{Connection, Endpoint, tray};
use crate::Pack;
use crate::collection::Pick;
use crate::settings::Setting;
use crate::visits::INTERVALS;
use anyhow::{Result, ensure};
use std::ffi::OsString;
use std::io;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::ptr::null;

use sprites::{Action, Gravity, Id, Scene, ScreenEdges};
use windows_sys::Win32::Foundation::{HWND, POINT};
use windows_sys::Win32::System::Com::{CoInitialize, CoTaskMemFree, CoUninitialize};
use windows_sys::Win32::UI::Controls::Dialogs::*;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::w;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Command {
    Apply(Id, Action),
    Info(Id),
    Setting(Setting),
    Pause,
    Offline,
    Relay,
    AutoMove(bool),
    AlwaysOnTop(bool),
    SpriteLimit(usize),
    AddPip,
    Open,
    Browse,
    Explorer,
    CloseBrowser,
    AddFolder,
    ForgetFolder(usize),
    Refresh(usize),
    Visits(u32),
    Invite(Pick),
    Place(Pick, (i32, i32)),
    Farewell(Id),
    Remove(Id),
    RemoveType(Id),
    Quit,
}

struct Menu {
    handle: HMENU,
    commands: Vec<Command>,
}

impl Drop for Menu {
    fn drop(&mut self) {
        unsafe { DestroyMenu(self.handle) };
    }
}

impl Menu {
    fn empty() -> io::Result<Self> {
        let handle = unsafe { CreatePopupMenu() };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self { handle, commands: Vec::new() })
    }

    fn new(
        scene: &Scene,
        target: Option<Id>,
        paused: bool,
        visit_seconds: u32,
        always_on_top: bool,
        connection: Connection,
        relay: Option<&Endpoint>,
    ) -> io::Result<Self> {
        let mut menu = Self::empty()?;
        if let Some(id) = target {
            menu.item("Sprite &info…", Command::Info(id), false, true)?;
            menu.separator()?;
            menu.character(scene, id)?;
        }
        menu.item(if paused { "Res&ume all" } else { "Pa&use all" }, Command::Pause, false, true)?;
        if target.is_none() {
            menu.item("Auto mo&ve", Command::AutoMove(!scene.auto_move()), scene.auto_move(), true)?;
            menu.item("Always on &top", Command::AlwaysOnTop(!always_on_top), always_on_top, true)?;
            menu.sprite_limit(scene.sprite_limit())?;
            menu.separator()?;
        }
        menu.choices(
            if target.is_some() { "Gra&vity (all sprites)" } else { "&Gravity" },
            Setting::Gravity(scene.gravity()),
            Command::Setting,
            &[
                ("&On", Setting::Gravity(Gravity::On)),
                ("O&ff", Setting::Gravity(Gravity::Off)),
                ("Toward &mouse", Setting::Gravity(Gravity::Mouse)),
            ],
        )?;
        menu.choices(
            if target.is_some() { "&Screen edges (all sprites)" } else { "&Screen edges" },
            Setting::Edges(scene.screen_edges()),
            Command::Setting,
            &[
                ("&Bounce", Setting::Edges(ScreenEdges::Bounce)),
                ("Wrap &sides", Setting::Edges(ScreenEdges::WrapSides)),
                ("Wrap &all edges", Setting::Edges(ScreenEdges::Wrap)),
            ],
        )?;
        menu.separator()?;
        if let Some(id) = target {
            menu.item("Say &goodbye", Command::Farewell(id), false, scene.get(id).is_some_and(|actor| !actor.exiting()))?;
            menu.item("R&emove this sprite", Command::Remove(id), false, true)?;
            let count = scene.count_type(id);
            menu.item(&format!("Remove this &type ({count})"), Command::RemoveType(id), false, count > 1)?;
            menu.item("Close &all sprites", Command::Quit, false, true)?;
        } else {
            menu.item("Add &Pip", Command::AddPip, false, scene.can_add(1))?;
            menu.item("&Open packs…", Command::Open, false, scene.can_add(1))?;
            menu.item("Browse &collections…", Command::Browse, false, true)?;
            menu.item("Surprise &me", Command::Invite(Pick::Surprise), false, scene.can_add(1))?;
            let visits = menu.choices("&Automatic visits", visit_seconds, Command::Visits, &INTERVALS)?;
            if !INTERVALS.iter().any(|&(_, seconds)| seconds == visit_seconds) {
                let unit = if visit_seconds == 1 { "second" } else { "seconds" };
                note(visits, &format!("Every {visit_seconds} {unit} this session"))?;
            }
            let selected = match connection {
                Connection::Offline => Command::Offline,
                Connection::Connecting | Connection::Online(_) => Command::Relay,
            };
            let label = match relay {
                None => "O&nline",
                Some(endpoint) if endpoint.hosted() => "&Hosted relay",
                Some(_) => "&Local relay",
            };
            menu.choices(
                &tray::caption("&Network", connection),
                selected,
                |command| command,
                &[("&Offline", Command::Offline), (label, Command::Relay)],
            )?;
            menu.separator()?;
            menu.item("&File Explorer…", Command::Explorer, false, true)?;
            menu.item("E&xit Sprites", Command::Quit, false, true)?;
        }
        Ok(menu)
    }

    fn sprite_limit(&mut self, selected: usize) -> io::Result<()> {
        let mut limits = vec![1, 2, 3, 4, 5, 10, 20, 50, Scene::MAX_CHARACTERS];
        if let Err(index) = limits.binary_search(&selected) {
            limits.insert(index, selected);
        }
        let choices: Vec<_> = limits.into_iter().map(|n| (n.to_string(), n)).collect();
        self.choices("Sprite &limit", selected, Command::SpriteLimit, &choices)?;
        Ok(())
    }

    fn character(&mut self, scene: &Scene, id: Id) -> io::Result<()> {
        let actor = scene.get(id).ok_or(io::ErrorKind::NotFound)?;
        let roam = if scene.auto_move() { "&Roam" } else { "&Roam when Auto move is on" };
        for (action, label, checked) in [(Action::Roam, roam, actor.roaming()), (Action::Physics, "&Physics", actor.physics())] {
            self.item(label, Command::Apply(id, action), checked, scene.available(id, action))?;
        }
        self.separator()?;
        for (n, label) in [(1, "&Duplicate"), (5, "Make &5 copies"), (10, "Make &10 copies")] {
            let action = Action::Duplicate(n);
            self.item(label, Command::Apply(id, action), false, scene.available(id, action))?;
        }
        self.separator()
    }

    fn command(&mut self, menu: HMENU, label: &str, command: Command, flags: u32) -> io::Result<()> {
        self.commands.push(command);
        append(menu, MF_STRING | flags, self.commands.len(), label)
    }

    fn item(&mut self, label: &str, command: Command, checked: bool, enabled: bool) -> io::Result<()> {
        let flags = if checked { MF_CHECKED } else { 0 } | if enabled { 0 } else { MF_GRAYED };
        self.command(self.handle, label, command, flags)
    }

    fn choices<T: Copy + PartialEq>(
        &mut self,
        label: &str,
        selected: T,
        command: fn(T) -> Command,
        choices: &[(impl AsRef<str>, T)],
    ) -> io::Result<HMENU> {
        let child = submenu(self.handle, label)?;
        let first = self.commands.len() as u32 + 1;
        let mut checked = 0;
        for (name, value) in choices {
            self.command(child, name.as_ref(), command(*value), 0)?;
            if *value == selected {
                checked = self.commands.len() as u32;
            }
        }
        if checked != 0 && unsafe { CheckMenuRadioItem(child, first, self.commands.len() as u32, checked, MF_BYCOMMAND) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(child)
    }

    fn separator(&self) -> io::Result<()> {
        append(self.handle, MF_SEPARATOR, 0, "")
    }
}

fn submenu(parent: HMENU, label: &str) -> io::Result<HMENU> {
    let child = unsafe { CreatePopupMenu() };
    if child.is_null() {
        return Err(io::Error::last_os_error());
    }
    // Once attached the parent owns the submenu, including on a later error.
    if let Err(error) = append(parent, MF_POPUP, child as usize, label) {
        unsafe { DestroyMenu(child) };
        return Err(error);
    }
    Ok(child)
}

fn literal(text: &str) -> String {
    text.replace('&', "&&").replace(char::is_control, " ")
}

fn note(menu: HMENU, text: &str) -> io::Result<()> {
    append(menu, MF_STRING | MF_GRAYED, 0, &literal(text))
}

fn append(menu: HMENU, flags: u32, id: usize, label: &str) -> io::Result<()> {
    let label: Vec<_> = label.encode_utf16().chain([0]).collect();
    if unsafe { AppendMenuW(menu, flags, id, label.as_ptr()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub(super) fn show(
    world: &super::World,
    target: Option<Id>,
    owner: HWND,
    point: POINT,
    relay: Option<&Endpoint>,
) -> io::Result<Option<Command>> {
    let menu = Menu::new(
        &world.client.scene,
        target,
        world.playback.paused(),
        world.playback.visits.seconds(),
        world.always_on_top,
        world.client.connection(),
        relay,
    )?;
    let mut flags = TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY;
    if target.is_none() {
        // A notification-area menu needs a foreground owner to dismiss on an outside click.
        unsafe { SetForegroundWindow(owner) };
        flags |= TPM_BOTTOMALIGN | TPM_CENTERALIGN;
    }
    let selected = unsafe { TrackPopupMenuEx(menu.handle, flags, point.x, point.y, owner, null()) };
    if target.is_none() {
        unsafe { PostMessageW(owner, WM_NULL, 0, 0) };
    }
    Ok((selected > 0).then(|| menu.commands[selected as usize - 1]))
}

pub(super) fn choose_link(owner: HWND, button: HWND, links: &[String]) -> io::Result<Option<usize>> {
    let menu = Menu::empty()?;
    for (index, url) in links.iter().enumerate() {
        append(menu.handle, MF_STRING, index + 1, &literal(url))?;
    }
    let mut rect = Default::default();
    if unsafe { GetWindowRect(button, &mut rect) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let flags = TPM_RETURNCMD | TPM_NONOTIFY | TPM_BOTTOMALIGN;
    let selected = unsafe { TrackPopupMenuEx(menu.handle, flags, rect.left, rect.top, owner, null()) };
    Ok((selected as usize).checked_sub(1))
}

pub(super) fn choose_folder(owner: HWND) -> Result<Option<PathBuf>> {
    let mut display = [0u16; 260];
    let dialog = BROWSEINFOW {
        hwndOwner: owner,
        pszDisplayName: display.as_mut_ptr(),
        lpszTitle: w!("Add a collection. Sprites looks for .spr files in this folder and its subfolders."),
        ulFlags: BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE | BIF_EDITBOX | BIF_NONEWFOLDERBUTTON,
        ..Default::default()
    };
    let mut path = vec![0; 32768];
    unsafe {
        ensure!(CoInitialize(null()) >= 0, "Could not initialize the folder picker");
        let item = SHBrowseForFolderW(&dialog);
        let selected = !item.is_null() && SHGetPathFromIDListEx(item, path.as_mut_ptr(), path.len() as u32, GPFIDL_DEFAULT) != 0;
        CoTaskMemFree(item.cast());
        CoUninitialize();
        if item.is_null() {
            return Ok(None);
        }
        ensure!(selected, "Choose a local collection folder");
    }
    let len = path.iter().position(|&word| word == 0).unwrap_or(path.len());
    Ok(Some(OsString::from_wide(&path[..len]).into()))
}

pub(super) fn choose_packs(owner: HWND) -> Result<Option<Vec<Pack>>> {
    let mut files = vec![0u16; 65536];
    let mut dialog = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrFilter: w!("Sprite packs (*.spr, *.spi)\0*.spr;*.spi\0"),
        lpstrTitle: w!("Open sprite packs"),
        lpstrFile: files.as_mut_ptr(),
        nMaxFile: files.len() as u32,
        Flags: OFN_EXPLORER | OFN_ALLOWMULTISELECT | OFN_FILEMUSTEXIST | OFN_HIDEREADONLY | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    if unsafe { GetOpenFileNameW(&mut dialog) } == 0 {
        let error = unsafe { CommDlgExtendedError() };
        ensure!(error == 0, "Could not open the file picker ({error:#x})");
        return Ok(None);
    }
    Ok(selection(&files))
}

fn selection(files: &[u16]) -> Option<Vec<Pack>> {
    // Explorer returns one full path, or a directory followed by several leaf names.
    let mut parts = files.split(|&c| c == 0).take_while(|s| !s.is_empty()).map(OsString::from_wide);
    let first = PathBuf::from(parts.next()?);
    let mut packs: Vec<_> = parts.map(|name| Pack::File(first.join(name))).collect();
    if packs.is_empty() {
        packs.push(Pack::File(first));
    }
    Some(packs)
}

pub(super) fn warn(owner: HWND, error: &anyhow::Error) {
    let message: Vec<_> = format!("{error:#}").encode_utf16().chain([0]).collect();
    unsafe { MessageBoxW(owner, message.as_ptr(), w!("Sprites"), MB_OK | MB_ICONWARNING) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use sprites::{Desktop, Sprite};

    impl Menu {
        fn command_id(&self, command: Command) -> u32 {
            self.commands.iter().position(|c| *c == command).unwrap() as u32 + 1
        }

        fn flags(&self, command: Command) -> u32 {
            let state = unsafe { GetMenuState(self.handle, self.command_id(command), MF_BYCOMMAND) };
            assert_ne!(state, u32::MAX);
            state
        }
    }

    #[test]
    fn the_network_menu_distinguishes_the_public_network_from_session_overrides() {
        let scene = Scene::new(Desktop::new([[0, 0, 640, 480]]).unwrap());
        let local = "127.0.0.1:7171".parse().unwrap();
        let hosted = "wss://relay.example/v2".parse().unwrap();
        for (relay, label) in [(None, "Online"), (Some(&local), "Local relay"), (Some(&hosted), "Hosted relay")] {
            let tray = Menu::new(&scene, None, false, 0, true, Connection::Offline, relay).unwrap();
            let mut text = [0; 64];
            let len =
                unsafe { GetMenuStringW(tray.handle, tray.command_id(Command::Relay), text.as_mut_ptr(), text.len() as i32, MF_BYCOMMAND) };
            assert_eq!(String::from_utf16_lossy(&text[..len as usize]).replace('&', ""), label);
        }
    }

    #[test]
    fn the_tray_shows_one_network_choice_and_character_menus_stay_local() {
        let mut scene = Scene::new(Desktop::new([[0, 0, 640, 480]]).unwrap());
        let id = scene.add(&Pack::Pip.load().unwrap(), (20, 100), None, None);
        for (connection, selected) in
            [(Connection::Offline, Command::Offline), (Connection::Connecting, Command::Relay), (Connection::Online(2), Command::Relay)]
        {
            let tray = Menu::new(&scene, None, false, 0, true, connection, None).unwrap();
            let menu = Menu::new(&scene, Some(id), false, 0, true, connection, None).unwrap();
            for choice in [Command::Offline, Command::Relay] {
                assert_eq!(tray.flags(choice) & MF_CHECKED != 0, choice == selected);
                assert_eq!(tray.flags(choice) & MF_GRAYED, 0);
                assert!(!menu.commands.contains(&choice));
            }
        }
    }

    #[test]
    fn the_tray_starts_with_pause_or_resume_and_respects_the_scene_limit() {
        let pack = Sprite::load("examples/pip.spr").unwrap();
        let mut scene = Scene::new(Desktop::new([[0, 0, 640, 480]]).unwrap());
        let id = scene.add(&pack, (20, 100), None, None);
        for (paused, label) in [(false, "Pause all"), (true, "Resume all")] {
            let menu = Menu::new(&scene, None, paused, 0, true, Connection::Offline, None).unwrap();
            assert_eq!(menu.commands.first(), Some(&Command::Pause));
            assert!(menu.commands.contains(&Command::Browse));
            assert!(menu.commands.contains(&Command::Explorer));
            let mut text = [0; 64];
            let n = unsafe { GetMenuStringW(menu.handle, 0, text.as_mut_ptr(), text.len() as i32, MF_BYPOSITION) };
            assert_eq!(String::from_utf16(&text[..n as usize]).unwrap().replace('&', ""), label);
            assert_eq!(menu.commands.last(), Some(&Command::Quit));
            for &command in &menu.commands {
                assert!(!matches!(command, Command::Apply(..) | Command::Remove(_) | Command::Farewell(_)));
                if matches!(command, Command::AddPip | Command::Open | Command::Browse | Command::Invite(_)) {
                    assert_eq!(menu.flags(command) & MF_GRAYED == 0, command == Command::Browse || scene.can_add(1));
                }
            }
            scene.perform(id, Action::Duplicate(Scene::MAX_CHARACTERS - 1));
        }
    }

    #[test]
    fn remove_type_counts_separate_builtin_invitations_and_excludes_local_lookalikes() {
        let mut scene = Scene::new(Desktop::new([[0, 0, 640, 480]]).unwrap());
        let first = scene.add(&Pack::Pip.load().unwrap(), (10, 50), None, None);
        let local = scene.add(&Sprite::load("examples/pip.spr").unwrap(), (80, 50), None, None);
        let menu = Menu::new(&scene, Some(first), false, 0, true, Connection::Offline, None).unwrap();
        assert_eq!(menu.flags(Command::Info(first)) & MF_GRAYED, 0);
        assert_ne!(menu.flags(Command::RemoveType(first)) & MF_GRAYED, 0);
        scene.add(&Pack::Pip.load().unwrap(), (150, 50), None, None);
        let menu = Menu::new(&scene, Some(first), false, 0, true, Connection::Offline, None).unwrap();
        assert_eq!(menu.flags(Command::RemoveType(first)) & MF_GRAYED, 0);
        assert_eq!(scene.count_type(first), 2);
        scene.remove_type(first);
        assert_eq!(scene.frames().next().unwrap().0, local);
    }

    #[test]
    fn tray_checkmarks_follow_live_settings_and_individual_roam_stays_editable() {
        let pack = Sprite::load("examples/pip.spr").unwrap();
        let mut scene = Scene::new(Desktop::new([[0, 0, 640, 480]]).unwrap());
        let id = scene.add(&pack, (20, 100), None, Some(7));
        for (auto_move, top, limit) in [(false, true, 1), (true, false, 10), (false, false, 7)] {
            scene.set_auto_move(auto_move);
            scene.set_sprite_limit(limit);
            let menu = Menu::new(&scene, None, false, 0, top, Connection::Offline, None).unwrap();
            let checked = |cmd| {
                let flags = menu.flags(cmd);
                assert_eq!(flags & MF_GRAYED, 0);
                flags & MF_CHECKED != 0
            };
            assert_eq!(checked(Command::AutoMove(!auto_move)), auto_move);
            assert_eq!(checked(Command::AlwaysOnTop(!top)), top);
            assert!(checked(Command::SpriteLimit(limit)));
            for &cmd in &menu.commands {
                if let Command::SpriteLimit(value) = cmd {
                    assert_eq!(checked(cmd), value == limit);
                }
            }
            let character = Menu::new(&scene, Some(id), false, 0, top, Connection::Offline, None).unwrap();
            let flags = character.flags(Command::Apply(id, Action::Roam));
            assert_eq!(flags & (MF_GRAYED | MF_CHECKED), MF_CHECKED);
            assert!(
                !character
                    .commands
                    .iter()
                    .any(|cmd| matches!(cmd, Command::AutoMove(_) | Command::AlwaysOnTop(_) | Command::SpriteLimit(_)))
            );
        }
    }

    #[test]
    fn file_picker_accepts_one_absolute_path_or_several_unicode_names() {
        assert!(selection(&[0, 0]).is_none());
        let paths = |s: &str| selection(&s.encode_utf16().collect::<Vec<_>>()).unwrap();
        assert_eq!(paths("C:\\my packs\\fox.spr\0\0"), [Pack::File(r"C:\my packs\fox.spr".into())]);
        assert_eq!(
            paths("D:\\packs\0little fox.spr\0星.spi\0\0"),
            [Pack::File(r"D:\packs\little fox.spr".into()), Pack::File(r"D:\packs\星.spi".into())]
        );
    }

    #[test]
    fn another_characters_menu_shows_the_current_desktop_settings() {
        let pack = Sprite::load("examples/pip.spr").unwrap();
        let mut scene = Scene::new(Desktop::new([[0, 0, 640, 480]]).unwrap());
        let first = scene.add(&pack, (20, 120), None, None);
        let second = scene.add(&pack, (320, 120), None, None);
        scene.perform(second, Action::Physics);
        for (gravity, edges) in
            [(Gravity::On, ScreenEdges::Bounce), (Gravity::Mouse, ScreenEdges::Wrap), (Gravity::Off, ScreenEdges::WrapSides)]
        {
            scene.set_gravity(gravity);
            scene.set_screen_edges(edges);
            for target in [Some(first), Some(second), None] {
                let menu = Menu::new(&scene, target, false, 0, true, Connection::Offline, None).unwrap();
                let mut checked = Vec::new();
                for &command in &menu.commands {
                    if let Command::Setting(setting) = command {
                        let state = menu.flags(command);
                        assert_eq!(state & MF_GRAYED, 0);
                        if state & MF_CHECKED != 0 {
                            checked.push(setting);
                        }
                    }
                }
                assert_eq!(checked, [Setting::Gravity(gravity), Setting::Edges(edges)]);
            }
        }
    }

    #[test]
    fn native_menu_reflects_current_physics_and_roaming_without_showing_it() {
        let sprite = Sprite::load("examples/pip.spr").unwrap();
        let mut scene = Scene::new(Desktop::new([[0, 0, 640, 480]]).unwrap());
        let id = scene.add(&sprite, (32, 447), None, Some(5));
        for pinned in [false, true] {
            let menu = Menu::new(&scene, Some(id), false, 0, true, Connection::Offline, None).unwrap();
            assert!(!menu.commands.contains(&Command::Explorer));
            let flags = |action| menu.flags(Command::Apply(id, action));
            assert_eq!(flags(Action::Physics) & MF_CHECKED == 0, pinned);
            assert_eq!(flags(Action::Roam) & MF_GRAYED != 0, pinned);
            assert!(!menu.commands.contains(&Command::Apply(id, Action::Jump)));
            assert!(!menu.commands.contains(&Command::Apply(id, Action::DropThrough)));
            scene.perform(id, Action::Physics);
        }
    }
}
