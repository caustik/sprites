//! Explorer transfers ownership of a DROPFILES block. Copy only its bounded
//! UTF-16 paths in the window procedure and finish the drop immediately.

use crate::Pack;
use anyhow::{Result, ensure};
use sprites::Scene;
use std::collections::VecDeque;
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use windows_sys::Win32::UI::Shell::{DragFinish, DragQueryFileW, HDROP};

pub(super) type Queue = VecDeque<Result<Vec<PathBuf>>>;

struct Files(HDROP);

impl Drop for Files {
    fn drop(&mut self) {
        unsafe { DragFinish(self.0) };
    }
}

// The handle must come from WM_DROPFILES and may only be consumed once.
pub(super) unsafe fn receive(handle: HDROP) -> Result<Vec<PathBuf>> {
    let files = Files(handle);
    let count = unsafe { DragQueryFileW(files.0, u32::MAX, std::ptr::null_mut(), 0) };
    ensure!((1..=Scene::MAX_CHARACTERS).contains(&(count as usize)), "Drop up to {} items at a time", Scene::MAX_CHARACTERS);
    let mut paths = Vec::with_capacity(count as usize);
    let mut remaining = 65536;
    let mut buf = Vec::new();
    for index in 0..count {
        let len = unsafe { DragQueryFileW(files.0, index, std::ptr::null_mut(), 0) };
        ensure!(len > 0 && len < remaining, "Could not read the dropped filenames");
        remaining -= len + 1;
        buf.resize(len as usize + 1, 0);
        let copied = unsafe { DragQueryFileW(files.0, index, buf.as_mut_ptr(), len + 1) };
        ensure!(copied == len, "Incomplete filename");
        paths.push(PathBuf::from(OsString::from_wide(&buf[..len as usize])));
    }
    Ok(paths)
}

pub(super) struct Selection {
    pub packs: Vec<Pack>,
    pub folders: Vec<PathBuf>,
}

impl Selection {
    // Validate the whole selection before adding any folder or inviting a group.
    pub fn read(paths: Vec<PathBuf>) -> Result<Self> {
        let mut packs = Vec::new();
        let mut folders = Vec::new();
        for path in paths {
            let metadata = sprites_windows::inspect(&path)?;
            if metadata.is_dir() {
                folders.push(path);
            } else {
                ensure!(metadata.is_file() && sprites_windows::supported(&path), "Drop local .spr or .spi files or folders");
                packs.push(Pack::File(path));
            }
        }
        Ok(Self { packs, folders })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Cast;
    use crate::collection::Library;
    use crate::desktop::Browser;
    use crate::settings::Preferences;
    use sprites::Desktop;
    use std::fs;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock};
    use windows_sys::Win32::UI::Shell::DROPFILES;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GWL_EXSTYLE, GetWindowLongW, SendMessageW, WM_DROPFILES, WS_EX_ACCEPTFILES};

    // Deliver a real wide DROPFILES block to a hidden library, without pointer input.
    fn send(browser: &Browser, paths: &[PathBuf]) {
        assert_ne!(unsafe { GetWindowLongW(browser.hwnd, GWL_EXSTYLE) } as u32 & WS_EX_ACCEPTFILES, 0);
        let mut words = Vec::new();
        for path in paths {
            words.extend(path.as_os_str().encode_wide());
            words.push(0);
        }
        words.push(0);
        let offset = size_of::<DROPFILES>();
        unsafe {
            let block = GlobalAlloc(GMEM_MOVEABLE, offset + words.len() * 2);
            let ptr = GlobalLock(block).cast::<u8>();
            assert!(!ptr.is_null());
            ptr.cast::<DROPFILES>().write(DROPFILES { pFiles: offset as u32, fWide: 1, ..Default::default() });
            std::ptr::copy_nonoverlapping(words.as_ptr(), ptr.add(offset).cast(), words.len());
            GlobalUnlock(block);
            SendMessageW(browser.hwnd, WM_DROPFILES, block as usize, 0);
            assert_eq!(GlobalSize(block), 0);
        }
    }

    #[test]
    fn mixed_drop_preserves_unicode_adds_each_folder_once_and_opens_files_as_a_group() {
        let home = tempfile::tempdir().unwrap();
        let folder = home.path().join("星 & friends");
        let second = home.path().join("A second collection");
        fs::create_dir(&folder).unwrap();
        fs::create_dir(&second).unwrap();
        let star = folder.join("Étoile 星.SPR");
        let wish = folder.join("wish.spi");
        fs::copy("examples/glint.spr", &star).unwrap();
        fs::copy("examples/wish.spi", &wish).unwrap();
        fs::copy("examples/lights.png", folder.join("lights.png")).unwrap();

        let mut library = Library::default();
        let browser = Browser::new(&library, Default::default(), |_, _| Ok(())).unwrap();
        send(&browser, &[folder.clone(), star.clone(), second.clone(), folder.clone(), wish.clone()]);
        let selection = browser.take_drop().unwrap().unwrap();
        assert!(browser.take_drop().is_none());
        assert_eq!(selection.packs, [Pack::File(star), Pack::File(wish)]);
        assert_eq!(Cast::load(&selection.packs).unwrap().sprites.len(), 2);
        browser.add_folders(&mut library, selection.folders).unwrap();
        assert_eq!(library.collections().len(), 3);
        assert_eq!(library.collections()[0].wait_for_index().entries[1].pack, Pack::PIP);
        assert_eq!(library.collections()[1].wait_for_index().entries.len(), 1);
        assert!(library.collections()[2].wait_for_index().entries.is_empty());
        let mut scene = Scene::new(Desktop::new([[0, 0, 320, 200]]).unwrap());
        let file = Some(home.path().join("settings.json"));
        Preferences::load(file.clone(), &mut scene, &[]).set_folders(library.folders()).unwrap();
        let saved = Preferences::load(file, &mut scene, &[]);
        assert_eq!(saved.folders().collect::<Vec<_>>(), [folder, second]);
    }

    #[test]
    fn invalid_or_oversized_drops_do_not_poison_the_next_invitation() {
        let browser = Browser::new(&Library::default(), Default::default(), |_, _| Ok(())).unwrap();
        let root = std::path::absolute("examples").unwrap();
        let file = root.join("pip.spr");
        send(&browser, &[root.clone(), file.clone(), root.join("pip.png")]);
        send(&browser, &vec![file.clone(); Scene::MAX_CHARACTERS + 1]);
        send(&browser, &[PathBuf::from(r"\\server\share\pip.spr")]);
        send(&browser, std::slice::from_ref(&file));
        for _ in 0..3 {
            assert!(browser.take_drop().unwrap().is_err());
        }
        assert_eq!(browser.take_drop().unwrap().unwrap().packs, [Pack::File(file)]);
        assert!(browser.take_drop().is_none());
    }
}
