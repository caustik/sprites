//! Each checkbox reflects registration for this copy of Sprites.

use super::{Icons, Thumbnails, registration};
use anyhow::Result;
use sprites_windows::icon::{self, WindowIcons};
use std::cell::Cell;
use std::io;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::{BST_CHECKED, CheckDlgButton, DRAWITEMSTRUCT, IsDlgButtonChecked};
use windows_sys::Win32::UI::HiDpi::*;

use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::w;

const DIALOG: usize = 100;
const HEADER: i32 = 101;
const OPEN: i32 = 102;
const THUMBNAILS: i32 = 103;
const ICONS: i32 = 104;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn warn(hwnd: HWND, error: &anyhow::Error) {
    unsafe { MessageBoxW(hwnd, wide(&format!("{error:#}")).as_ptr(), w!("Sprites"), MB_OK | MB_ICONWARNING) };
}

struct Appearance {
    _icons: WindowIcons,
    label: HFONT,
}

impl Appearance {
    fn apply(hwnd: HWND) -> Self {
        unsafe {
            let dpi = GetDpiForWindow(hwnd);
            let icons = WindowIcons::attach(hwnd, dpi);
            let label = font(15, dpi as i32, 600);
            for id in [OPEN, THUMBNAILS, ICONS] {
                SendDlgItemMessageW(hwnd, id, WM_SETFONT, label as usize, 1);
            }
            Self { _icons: icons, label }
        }
    }
}

impl Drop for Appearance {
    fn drop(&mut self) {
        unsafe { DeleteObject(self.label) };
    }
}

#[derive(Default)]
struct Settings {
    appearance: Cell<Option<Appearance>>,
}

fn update(hwnd: HWND) -> Result<()> {
    display(hwnd, registration::open_with_installed()?, Thumbnails.installed()?, Icons.installed()?);
    Ok(())
}

fn display(hwnd: HWND, open: bool, thumbnails: bool, icons: bool) {
    unsafe {
        CheckDlgButton(hwnd, OPEN, open.into());
        CheckDlgButton(hwnd, THUMBNAILS, thumbnails.into());
        CheckDlgButton(hwnd, ICONS, icons.into());
    }
}

fn click(hwnd: HWND, id: i32) -> Result<()> {
    let turn_on = unsafe { IsDlgButtonChecked(hwnd, id) != BST_CHECKED };
    match id {
        OPEN => registration::open_with(turn_on)?,
        THUMBNAILS => Thumbnails.set(turn_on)?,
        ICONS => Icons.set(turn_on)?,
        _ => return Ok(()),
    }
    update(hwnd)
}

unsafe extern "system" fn dialog(hwnd: HWND, message: u32, wp: WPARAM, lp: LPARAM) -> isize {
    if message == WM_INITDIALOG {
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, lp) };
    }
    // The caller retains the settings until the modal loop returns. Win32
    // can reenter this procedure, including from an error message.
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const Settings;
    let Some(settings) = (unsafe { ptr.as_ref() }) else { return 0 };
    let result = match message {
        WM_INITDIALOG | WM_DPICHANGED => {
            settings.appearance.set(Some(Appearance::apply(hwnd)));
            if message == WM_DPICHANGED {
                return 0;
            }
            update(hwnd)
        }
        WM_CTLCOLORDLG | WM_CTLCOLORSTATIC => unsafe {
            SetBkColor(wp as HDC, GetSysColor(COLOR_WINDOW));
            if message == WM_CTLCOLORSTATIC && GetDlgCtrlID(lp as HWND) == -1 && GetSysColor(COLOR_WINDOW) == 0xffffff {
                SetTextColor(wp as HDC, 0x766555);
            }
            return GetSysColorBrush(COLOR_WINDOW) as isize;
        },
        WM_DRAWITEM if wp == HEADER as usize && lp != 0 => {
            header(unsafe { &*(lp as *const DRAWITEMSTRUCT) });
            Ok(())
        }
        WM_COMMAND if wp >> 16 == BN_CLICKED as usize => match wp as i32 {
            IDOK | IDCANCEL => {
                unsafe { EndDialog(hwnd, 1) };
                Ok(())
            }
            id => click(hwnd, id),
        },
        _ => return 0,
    };
    if let Err(error) = result {
        warn(hwnd, &error);
    }
    1
}

fn font(size: i32, dpi: i32, weight: i32) -> HFONT {
    unsafe {
        CreateFontW(
            -(size * dpi + 48) / 96,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET.into(),
            0,
            0,
            CLEARTYPE_QUALITY.into(),
            0,
            w!("Segoe UI"),
        )
    }
}

fn header(item: &DRAWITEMSTRUCT) {
    unsafe {
        let dc = item.hDC;
        let dpi = GetDpiForWindow(item.hwndItem) as i32;
        let px = |n| (n * dpi + 48) / 96;
        let saved = SaveDC(dc);
        SetDCBrushColor(dc, 0x3f2425);
        FillRect(dc, &item.rcItem, GetStockObject(DC_BRUSH));
        SetBkMode(dc, TRANSPARENT as i32);
        let side = px(48);
        let pip = icon::application(side as usize);
        DrawIconEx(dc, px(22), (item.rcItem.bottom - side) / 2, pip, side, side, 0, null_mut(), DI_NORMAL);
        DestroyIcon(pip);
        for (text, offset, size, weight, color) in
            [("File Explorer", -26, 22, 600, 0xffffff), ("For .spr and .spi files on this account", 4, 14, 400, 0xedd4ca)]
        {
            let font = font(size, dpi, weight);
            let previous = SelectObject(dc, font);
            SetTextColor(dc, color);
            let mut rect = RECT { left: px(86), top: item.rcItem.bottom / 2 + px(offset), ..item.rcItem };
            DrawTextW(dc, wide(text).as_ptr(), -1, &mut rect, DT_LEFT | DT_SINGLELINE | DT_NOPREFIX);
            SelectObject(dc, previous);
            DeleteObject(font);
        }
        RestoreDC(dc, saved);
    }
}

pub(super) fn show() -> Result<()> {
    let settings = Settings::default();
    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let result = DialogBoxParamW(GetModuleHandleW(null()), DIALOG as _, null_mut(), Some(dialog), (&raw const settings) as LPARAM);
        if result == -1 {
            let error = io::Error::last_os_error().into();
            warn(null_mut(), &error);
            return Err(error);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dialog_offers_only_the_three_registration_choices() {
        // No context keeps the dialog hidden and avoids touching the registry.
        unsafe {
            let hwnd = CreateDialogParamW(GetModuleHandleW(null()), DIALOG as _, null_mut(), Some(dialog), 0);
            assert!(!hwnd.is_null());
            assert_eq!(IsWindowVisible(hwnd), 0);
            let checked = |id| IsDlgButtonChecked(hwnd, id) == BST_CHECKED;
            display(hwnd, true, false, false);
            assert!(checked(OPEN) && !checked(THUMBNAILS) && !checked(ICONS));
            display(hwnd, false, false, true);
            assert!(!checked(OPEN) && !checked(THUMBNAILS) && checked(ICONS));
            display(hwnd, false, true, false);
            assert!(!checked(OPEN) && checked(THUMBNAILS) && !checked(ICONS));
            display(hwnd, true, true, true);
            assert!(checked(OPEN) && checked(THUMBNAILS) && checked(ICONS));
            let mut tab = GetNextDlgTabItem(hwnd, GetDlgItem(hwnd, OPEN), 0);
            for id in [THUMBNAILS, ICONS, IDOK, OPEN] {
                assert_eq!(GetDlgCtrlID(tab), id);
                tab = GetNextDlgTabItem(hwnd, tab, 0);
            }
            DestroyWindow(hwnd);
        }
    }
}
