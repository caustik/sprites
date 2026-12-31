//! One modeless description of a loaded pack. The card outlives the selected character.

use super::{browser::paint, menu};
use crate::collection::Library;
use anyhow::{Result, ensure};
use image::RgbaImage;
use sprites::{Source, Sprite};
use sprites_windows::icon::WindowIcons;
use std::cell::RefCell;
use std::io;
use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::Arc;
use std::time::Duration;
use windows_sys::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::{DRAWITEMSTRUCT, EM_GETLINECOUNT, ShowScrollBar};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::w;

const DIALOG: usize = 100;
const HEADER: i32 = 101;
const FILE_LABEL: i32 = 102;
const FILE: i32 = 103;
const CREDITS_LABEL: i32 = 104;
const CREDITS: i32 = 105;
const LINKS: i32 = 106;
// Bound the native popup independently of the scrollable list of credits.
const MAX_LINKS: usize = 32;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

// Only explicit web addresses can be offered to the browser. Pack text is
// never a shell verb, a local path, a custom protocol or a menu command.
fn web_link(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else { return false };
    if !scheme.eq_ignore_ascii_case("https") && !scheme.eq_ignore_ascii_case("http") {
        return false;
    }
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    !host.is_empty()
        && host.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'.'))
        && url.len() <= 2048
        && !url.contains(['\\', '"', '<', '>'])
        && !url.chars().any(|c| c.is_whitespace() || c.is_control())
}

struct Card {
    name: String,
    collection: String,
    file: String,
    credits: String,
    links: Vec<String>,
    portrait: Arc<RgbaImage>,
    appearance: RefCell<Option<(WindowIcons, paint::Fonts)>>,
}

impl Card {
    fn new(sprite: &Sprite, library: &Library) -> Self {
        let (file, collection) = match sprite.source() {
            Some(Source::Original(original)) => (original.filename().into(), Library::ORIGINALS.into()),
            Some(Source::Embedded(name)) => (name.clone(), Library::ORIGINALS.into()),
            Some(Source::File(path)) => {
                let file = path.to_string_lossy();
                let file = file.strip_prefix(r"\\?\").unwrap_or(&file);
                let collection = sprite.collection().map(str::to_owned).unwrap_or_else(|| {
                    library.nearest_folder(path).map_or_else(|| "Local file".into(), |folder| library.label(Some(folder)))
                });
                (file.to_owned(), collection)
            }
            None => ("In memory".into(), "Sprites".into()),
        };
        let name = Path::new(&file).file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let mut credits = String::new();
        let mut links = Vec::new();
        for credit in sprite.credits() {
            if !credits.is_empty() {
                credits.push_str("\r\n\r\n");
            }
            credits.push_str(&credit.description);
            if !credit.url.is_empty() {
                if !credit.description.is_empty() {
                    credits.push_str("\r\n");
                }
                credits.push_str(&credit.url);
                if links.len() < MAX_LINKS && web_link(&credit.url) && !links.contains(&credit.url) {
                    links.push(credit.url.clone());
                }
            }
        }
        if credits.is_empty() {
            credits.push_str("No credits listed for this sprite.");
        }
        let portrait = sprite.preview().sample(Duration::ZERO).image;
        Self { name, collection, file, credits: credits.replace('\0', "�"), links, portrait, appearance: RefCell::default() }
    }

    fn style(&self, hwnd: HWND) {
        unsafe {
            let dpi = GetDpiForWindow(hwnd);
            let icons = WindowIcons::attach(hwnd, dpi);
            let fonts = paint::Fonts::new(dpi as i32);
            for id in [FILE_LABEL, CREDITS_LABEL] {
                SendDlgItemMessageW(hwnd, id, WM_SETFONT, fonts.bold as usize, 1);
            }
            self.appearance.replace(Some((icons, fonts)));
        }
    }

    fn choose_link(&self, hwnd: HWND) -> Result<()> {
        let button = unsafe { GetDlgItem(hwnd, LINKS) };
        if let Some(index) = menu::choose_link(hwnd, button, &self.links)?
            && let Some(url) = self.links.get(index)
        {
            let result = unsafe { ShellExecuteW(hwnd, w!("open"), wide(url).as_ptr(), null(), null(), SW_SHOWNORMAL) };
            ensure!(result as isize > 32, "Could not open this address in your browser.");
        }
        Ok(())
    }
}

unsafe extern "system" fn dialog(hwnd: HWND, message: u32, wp: WPARAM, lp: LPARAM) -> isize {
    if message == WM_INITDIALOG {
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, lp) };
    }
    // Info owns the box until after DestroyWindow, including nested callbacks.
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const Card;
    let Some(card) = (unsafe { ptr.as_ref() }) else { return 0 };
    match message {
        WM_INITDIALOG | WM_DPICHANGED => unsafe {
            card.style(hwnd);
            if message == WM_INITDIALOG {
                SetDlgItemTextW(hwnd, FILE, wide(&card.file).as_ptr());
                SetDlgItemTextW(hwnd, CREDITS, wide(&card.credits).as_ptr());
                // The multiline field is 51 dialog units tall, just over six lines.
                let field = GetDlgItem(hwnd, CREDITS);
                let lines = SendMessageW(field, EM_GETLINECOUNT, 0, 0);
                ShowScrollBar(field, SB_VERT, (lines > 6).into());
                if card.links.is_empty() {
                    ShowWindow(GetDlgItem(hwnd, LINKS), SW_HIDE);
                }
                return 1;
            }
            return 0;
        },
        WM_CTLCOLORDLG | WM_CTLCOLORSTATIC => unsafe {
            let dc = wp as HDC;
            SetBkColor(dc, GetSysColor(COLOR_WINDOW));
            if message == WM_CTLCOLORSTATIC && GetSysColor(COLOR_WINDOW) == 0xffffff {
                let label = matches!(GetDlgCtrlID(lp as HWND), FILE_LABEL | CREDITS_LABEL);
                SetTextColor(dc, if label { 0x3d2224 } else { 0x685346 });
            }
            return GetSysColorBrush(COLOR_WINDOW) as isize;
        },
        WM_DRAWITEM if lp != 0 => {
            let appearance = card.appearance.borrow();
            let Some((_, fonts)) = &*appearance else { return 0 };
            let item = unsafe { &*(lp as *const DRAWITEMSTRUCT) };
            match wp as i32 {
                HEADER => paint::info_header(item, fonts, &card.name, &card.collection, &card.portrait),
                IDOK | LINKS => paint::info_button(item, fonts),
                _ => return 0,
            }
        }
        WM_COMMAND if wp >> 16 == BN_CLICKED as usize => match wp as i32 {
            IDOK | IDCANCEL => unsafe {
                ShowWindow(hwnd, SW_HIDE);
            },
            LINKS if !card.links.is_empty() => {
                if let Err(error) = card.choose_link(hwnd) {
                    menu::warn(hwnd, &error);
                }
            }
            _ => return 0,
        },
        WM_CLOSE => unsafe {
            ShowWindow(hwnd, SW_HIDE);
        },
        _ => return 0,
    }
    1
}

pub(super) struct Info {
    hwnd: HWND,
    _card: Box<Card>,
}

impl Info {
    pub(super) fn new(sprite: &Sprite, library: &Library) -> Result<Self> {
        let card = Box::new(Card::new(sprite, library));
        let hwnd =
            unsafe { CreateDialogParamW(GetModuleHandleW(null()), DIALOG as _, null_mut(), Some(dialog), (&raw const *card) as LPARAM) };
        if hwnd.is_null() {
            return Err(io::Error::last_os_error().into());
        }
        Ok(Self { hwnd, _card: card })
    }

    pub(super) fn show(&self) {
        unsafe { ShowWindow(self.hwnd, SW_SHOW) };
    }

    pub(super) fn closed(&self) -> bool {
        unsafe { IsWindowVisible(self.hwnd) == 0 }
    }

    pub(super) fn handle(&self, message: &MSG) -> bool {
        unsafe { (message.hwnd == self.hwnd || IsChild(self.hwnd, message.hwnd) != 0) && IsDialogMessageW(self.hwnd, message) != 0 }
    }
}

impl Drop for Info {
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.hwnd) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Pack;
    use serde_json::json;

    fn fixture(credits: serde_json::Value) -> Sprite {
        let definition = json!({"SPRITE_META_DATA":{"credits":credits},"SPRITE_STATE_DEFAULT":{"uri":"lights.png"}});
        Sprite::from_bytes(definition.to_string().as_bytes(), |_| Ok(include_bytes!("../../examples/lights.png").to_vec())).unwrap()
    }

    #[test]
    fn credit_text_cannot_execute_commands_or_disguise_a_non_web_target() {
        let url = "https://example.org/credits?a=1&b=2";
        let sprite = fixture(json!([
            {"description":"Fox & friends","url":url},
            {"description":"Another artist","url":url},
            {"description":"https://example.org/description","url":"file:///example.spr"},
            {"url":"sprites://not-a-website"},
            {"url":"https://example.org/\u{0}suffix"},
            {"url":"http://example.org/"}
        ]));
        let card = Card::new(&sprite, &Library::default());
        assert!(card.credits.contains("Fox & friends\r\nhttps://example.org/credits?a=1&b=2"));
        assert!(card.credits.contains("file:///example.spr"));
        assert!(!card.credits.contains('\0'));
        assert_eq!(card.links, [url, "http://example.org/"]);
        for input in ["C:\\example.exe", "javascript:void(0)", "https:///x", "https://user@host/", "https://site/ a", "https://x\\y"] {
            assert!(!web_link(input));
        }
    }

    #[test]
    fn a_library_pick_keeps_its_exact_source_and_direct_opens_use_the_nearest_folder() {
        use crate::collection::Pick;
        use std::fs;
        use windows_sys::Win32::Storage::FileSystem::GetShortPathNameW;

        let home = tempfile::Builder::new().prefix("Sprites collection ").tempdir().unwrap();
        let root = home.path().join("Garden");
        let nested = root.join("Lights");
        fs::create_dir_all(&nested).unwrap();
        let file = nested.join("Star.spr");
        fs::write(&file, include_bytes!("../../examples/wisp.spr")).unwrap();
        fs::write(nested.join("lights.png"), include_bytes!("../../examples/lights.png")).unwrap();

        // Exercise the extended path on every volume and an 8.3 alias where Windows provides one.
        let mut folders = vec![nested.clone(), nested.canonicalize().unwrap()];
        let long = wide(&root.to_string_lossy());
        let mut short = vec![0; long.len()];
        let len = unsafe { GetShortPathNameW(long.as_ptr(), short.as_mut_ptr(), short.len() as u32) } as usize;
        if len > 0 && len + 1 < long.len() {
            folders.push(Path::new(&String::from_utf16(&short[..len]).unwrap()).join("Lights"));
        }

        let mut library = Library::default();
        let folder = library.add(root).unwrap();
        library.collections()[folder].wait_for_index();
        let invitation = library.select(Pick::Named { collection: folder, entry: 0 }).unwrap();
        let direct = Sprite::load(&file).unwrap();
        for path in folders {
            let subfolder = library.add(path.clone()).unwrap();
            library.collections()[subfolder].wait_for_index();
            assert_eq!(Card::new(&direct, &library).collection, "Lights", "{}", path.display());
            library.forget(subfolder);
        }
        library.forget(folder);
        let invited = invitation.load().unwrap();
        drop(home);
        assert_eq!(Card::new(&direct, &library).collection, "Local file");
        let card = Card::new(&invited, &library);
        assert_eq!(card.collection, "Garden");
        assert_eq!(card.name, "Star");
        assert_eq!(direct.source(), invited.source());
    }

    #[test]
    fn the_hidden_info_window_keeps_short_credits_compact_and_long_credits_scrollable() {
        let library = Library::default();
        let empty = Info::new(&fixture(json!([])), &library).unwrap();
        let original = Pack::Pip.load().unwrap();
        let pip = Info::new(&original, &library).unwrap();
        assert_eq!(pip._card.collection, Library::ORIGINALS);
        assert_eq!(pip._card.portrait.dimensions(), original.dimensions());
        assert!(pip._card.credits.contains("Aaron (caustik)"));
        assert_eq!(pip._card.links, ["https://apu.software/", "https://creativecommons.org/licenses/by/4.0/"]);
        let many = fixture(
            json!([{"description":"First","url":"https://example.org/"},{"description":"Next"},{"description":"Last","url":"http://example.org/"}]),
        );
        let long = Info::new(&many, &library).unwrap();
        for (info, links, scroll) in [(&empty, false, false), (&pip, true, false), (&long, true, true)] {
            unsafe {
                assert_eq!(IsWindowVisible(info.hwnd), 0);
                let style = |id| GetWindowLongW(GetDlgItem(info.hwnd, id), GWL_STYLE) as u32;
                assert_eq!(style(LINKS) & WS_VISIBLE != 0, links);
                assert_eq!(style(CREDITS) & WS_VSCROLL != 0, scroll);
                assert_ne!(style(CREDITS) & ES_READONLY as u32, 0);
                assert_ne!(style(FILE) & ES_READONLY as u32, 0);
            }
        }
    }
}
