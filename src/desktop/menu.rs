//! Native menus and file pickers run on the desktop thread.

use super::Command;
use crate::Pack;
use anyhow::{Result, ensure};
use std::ffi::OsString;
use std::io;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::ptr::null;

use sprites::{Action, Id, Scene};
use windows_sys::Win32::Foundation::{HWND, POINT};
use windows_sys::Win32::System::Com::{CoInitialize, CoTaskMemFree, CoUninitialize};
use windows_sys::Win32::UI::Controls::Dialogs::*;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::w;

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

    fn new(scene: &Scene, id: Id) -> io::Result<Self> {
        let mut menu = Self::empty()?;
        menu.item("Sprite &info…", Command::Info(id), false, true)?;
        menu.separator()?;
        let actor = scene.get(id).ok_or(io::ErrorKind::NotFound)?;
        let roam = if scene.auto_move() { "&Roam" } else { "&Roam when Auto move is on" };
        for (action, label, checked) in [(Action::Roam, roam, actor.roaming()), (Action::Physics, "&Physics", actor.physics())] {
            menu.item(label, Command::Apply(id, action), checked, scene.available(id, action))?;
        }
        menu.separator()?;
        for (n, label) in [(1, "&Duplicate"), (5, "Make &5 copies"), (10, "Make &10 copies")] {
            let action = Action::Duplicate(n);
            menu.item(label, Command::Apply(id, action), false, scene.available(id, action))?;
        }
        menu.separator()?;
        menu.item("Say &goodbye", Command::Farewell(id), false, !actor.exiting())?;
        menu.item("R&emove this sprite", Command::Remove(id), false, true)?;
        let count = scene.count_type(id);
        menu.item(&format!("Remove this &type ({count})"), Command::RemoveType(id), false, count > 1)?;
        Ok(menu)
    }

    fn tray() -> io::Result<Self> {
        let mut menu = Self::empty()?;
        menu.item("&Settings…", Command::Settings, false, true)?;
        menu.item("E&xit Sprites", Command::Quit, false, true)?;
        Ok(menu)
    }

    fn track(&self, owner: HWND, point: POINT, align: u32) -> Option<Command> {
        let flags = TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY | align;
        let selected = unsafe { TrackPopupMenuEx(self.handle, flags, point.x, point.y, owner, null()) };
        (selected > 0).then(|| self.commands[selected as usize - 1])
    }

    fn item(&mut self, label: &str, command: Command, checked: bool, enabled: bool) -> io::Result<()> {
        let flags = if checked { MF_CHECKED } else { 0 } | if enabled { 0 } else { MF_GRAYED };
        self.commands.push(command);
        append(self.handle, MF_STRING | flags, self.commands.len(), label)
    }

    fn separator(&self) -> io::Result<()> {
        append(self.handle, MF_SEPARATOR, 0, "")
    }
}

fn literal(text: &str) -> String {
    text.replace('&', "&&").replace(char::is_control, " ")
}

fn append(menu: HMENU, flags: u32, id: usize, label: &str) -> io::Result<()> {
    let label: Vec<_> = label.encode_utf16().chain([0]).collect();
    if unsafe { AppendMenuW(menu, flags, id, label.as_ptr()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub(super) fn show(scene: &Scene, target: Id, owner: HWND, point: POINT) -> io::Result<Option<Command>> {
    Ok(Menu::new(scene, target)?.track(owner, point, 0))
}

pub(super) fn tray(owner: HWND, point: POINT) -> io::Result<Option<Command>> {
    let menu = Menu::tray()?;
    // The notification-area owner must be foreground for outside clicks to dismiss the menu.
    unsafe { SetForegroundWindow(owner) };
    let selection = menu.track(owner, point, TPM_BOTTOMALIGN | TPM_CENTERALIGN);
    unsafe { PostMessageW(owner, WM_NULL, 0, 0) };
    Ok(selection)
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

pub(super) fn choose_sprites(owner: HWND) -> Result<Option<Vec<Pack>>> {
    let mut files = vec![0u16; 65536];
    let mut dialog = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrFilter: w!("Sprites (*.spr, *.spi)\0*.spr;*.spi\0"),
        lpstrTitle: w!("Open sprites"),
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

        fn label(&self, command: Command) -> String {
            let mut text = [0; 64];
            let len = unsafe { GetMenuStringW(self.handle, self.command_id(command), text.as_mut_ptr(), text.len() as i32, MF_BYCOMMAND) };
            String::from_utf16_lossy(&text[..len as usize]).replace('&', "")
        }

        fn flags(&self, command: Command) -> u32 {
            let state = unsafe { GetMenuState(self.handle, self.command_id(command), MF_BYCOMMAND) };
            assert_ne!(state, u32::MAX);
            state
        }
    }

    #[test]
    fn the_tray_only_offers_settings_and_exit() {
        let menu = Menu::tray().unwrap();
        assert_eq!(menu.commands, [Command::Settings, Command::Quit]);
        assert_eq!(menu.label(Command::Settings), "Settings…");
        assert_eq!(menu.label(Command::Quit), "Exit Sprites");
    }

    #[test]
    fn remove_type_counts_separate_builtin_invitations_and_excludes_local_lookalikes() {
        let mut scene = Scene::new(Desktop::new([[0, 0, 640, 480]]).unwrap());
        let first = scene.add(&Pack::PIP.load().unwrap(), (10, 50), None, None);
        let local = scene.add(&Sprite::load("examples/pip.spr").unwrap(), (80, 50), None, None);
        let menu = Menu::new(&scene, first).unwrap();
        assert_eq!(menu.flags(Command::Info(first)) & MF_GRAYED, 0);
        assert_ne!(menu.flags(Command::RemoveType(first)) & MF_GRAYED, 0);
        scene.add(&Pack::PIP.load().unwrap(), (150, 50), None, None);
        let menu = Menu::new(&scene, first).unwrap();
        assert_eq!(menu.flags(Command::RemoveType(first)) & MF_GRAYED, 0);
        assert_eq!(scene.count_type(first), 2);
        scene.remove_type(first);
        assert_eq!(scene.frames().next().unwrap().0, local);
    }

    #[test]
    fn the_character_menu_only_offers_actions_on_this_sprite_or_its_type() {
        let mut scene = Scene::new(Desktop::new([[0, 0, 640, 480]]).unwrap());
        let id = scene.add(&Pack::PIP.load().unwrap(), (20, 100), None, Some(7));
        for enabled in [false, true] {
            scene.set_auto_move(enabled);
            let menu = Menu::new(&scene, id).unwrap();
            let roam = Command::Apply(id, Action::Roam);
            assert_eq!(menu.label(roam), if enabled { "Roam" } else { "Roam when Auto move is on" });
            assert_eq!(menu.flags(roam) & (MF_GRAYED | MF_CHECKED), MF_CHECKED);
            for &command in &menu.commands {
                assert!(matches!(command, Command::Apply(actor, _) | Command::Info(actor) | Command::Farewell(actor) |
                    Command::Remove(actor) | Command::RemoveType(actor) if actor == id));
            }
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
    fn native_menu_reflects_current_physics_and_roaming_without_showing_it() {
        let sprite = Sprite::load("examples/pip.spr").unwrap();
        let mut scene = Scene::new(Desktop::new([[0, 0, 640, 480]]).unwrap());
        let id = scene.add(&sprite, (32, 447), None, Some(5));
        for pinned in [false, true] {
            let menu = Menu::new(&scene, id).unwrap();
            let flags = |action| menu.flags(Command::Apply(id, action));
            assert_eq!(flags(Action::Physics) & MF_CHECKED == 0, pinned);
            assert_eq!(flags(Action::Roam) & MF_GRAYED != 0, pinned);
            assert!(!menu.commands.contains(&Command::Apply(id, Action::Jump)));
            assert!(!menu.commands.contains(&Command::Apply(id, Action::DropThrough)));
            scene.perform(id, Action::Physics);
        }
    }
}
