//! A hidden top-level window receives Explorer broadcasts even when every
//! character is hidden. Only the outer desktop loop opens a menu.

use super::{Connection, surfaces::Change};
use anyhow::{Context, Result, ensure};
pub(super) use sprites_windows::icon::fox;
use std::io;
use std::os::windows::process::CommandExt;
use std::process::{Child, Command};
use std::ptr::{null, null_mut};
use std::sync::LazyLock;

use windows_sys::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
use windows_sys::Win32::UI::HiDpi::{GetDpiForSystem, GetSystemMetricsForDpi};
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::w;

const CLASS: *const u16 = w!("Sprites.Tray");
const ICON: u32 = 1;
const CALLBACK: u32 = WM_APP + 4;
const MENU: u32 = WM_APP + 5;
const NIN_KEYSELECT: u32 = NIN_SELECT | NINF_KEY;
const RETRY: usize = 1;
static TASKBAR_CREATED: LazyLock<u32> = LazyLock::new(|| unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) });

unsafe extern "system" fn window_proc(hwnd: HWND, message: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match message {
        // Handle system broadcasts once, even if all the sprite windows are hidden.
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE => {
            Change::Displays.request();
            0
        }
        WM_POWERBROADCAST if wp == PBT_APMRESUMEAUTOMATIC as usize => {
            Change::Resume.request();
            1
        }
        CALLBACK => {
            let event = lp as u32 & 0xffff;
            if (lp as u32 >> 16) == ICON && matches!(event, WM_CONTEXTMENU | NIN_SELECT | NIN_KEYSELECT) {
                unsafe { PostMessageW(hwnd, MENU, 0, 0) };
            }
            0
        }
        _ if message != 0 && message == *TASKBAR_CREATED => {
            // Delay re-registration until Explorer is ready. The timer also
            // survives a broadcast received inside a modal menu or file picker.
            unsafe { SetTimer(hwnd, RETRY, 100, None) };
            0
        }
        WM_CLOSE => 0,
        _ => unsafe { DefWindowProcW(hwnd, message, wp, lp) },
    }
}

pub(super) struct Tray {
    pub(super) hwnd: HWND,
    settings: Option<Child>,
    status: (bool, Connection),
}

pub(super) fn caption(label: &str, connection: Connection) -> String {
    match connection {
        Connection::Offline => label.to_owned(),
        Connection::Connecting => format!("{label} (waiting for relay)"),
        Connection::Online(count) => format!("{label} ({count} online)"),
    }
}

fn text<const N: usize>(value: &str) -> [u16; N] {
    let mut buffer = [0; N];
    for (dest, unit) in buffer[..N - 1].iter_mut().zip(value.encode_utf16()) {
        *dest = unit;
    }
    buffer
}

impl Tray {
    pub(super) fn new(module: HINSTANCE) -> io::Result<Self> {
        let class = WNDCLASSW { lpfnWndProc: Some(window_proc), hInstance: module, lpszClassName: CLASS, ..Default::default() };
        let hwnd = unsafe {
            if RegisterClassW(&class) == 0 {
                return Err(io::Error::last_os_error());
            }
            CreateWindowExW(WS_EX_TOOLWINDOW, CLASS, w!("Sprites"), WS_POPUP, 0, 0, 0, 0, null_mut(), null_mut(), module, null())
        };
        if hwnd.is_null() {
            return Err(io::Error::last_os_error());
        }
        let tray = Self { hwnd, settings: None, status: (false, Connection::Offline) };
        tray.refresh();
        Ok(tray)
    }

    // A second click returns to this desktop's existing dialog.
    pub(super) fn explorer(&mut self) -> Result<()> {
        if let Some(child) = self.settings.as_mut()
            && child.try_wait()?.is_none()
        {
            unsafe { EnumWindows(Some(activate_settings), child.id() as LPARAM) };
            return Ok(());
        }
        let helper = std::env::current_exe()?.with_file_name("sprites-shell.exe");
        let missing = "Keep sprites-shell.exe beside sprites.exe to manage File Explorer settings.";
        ensure!(sprites_windows::inspect(&helper).context(missing)?.is_file(), missing);
        let mut command = Command::new(helper);
        command.creation_flags(CREATE_NO_WINDOW).arg("settings");
        self.settings = Some(command.spawn().context("Could not open File Explorer settings")?);
        Ok(())
    }

    fn data(&self) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: self.hwnd, uID: ICON, ..Default::default() }
    }

    pub(super) fn update(&mut self, paused: bool, connection: Connection) {
        if self.status != (paused, connection) {
            self.status = (paused, connection);
            self.refresh();
        }
    }

    pub(super) fn notice(&self, message: &str) {
        let mut data = self.data();
        data.uFlags = NIF_INFO;
        data.dwInfoFlags = NIIF_WARNING;
        data.szInfoTitle = text("Sprites");
        data.szInfo = text(message);
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) };
    }

    fn refresh(&self) {
        let (paused, connection) = self.status;
        let mut data = self.data();
        data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
        data.uCallbackMessage = CALLBACK;
        data.szTip = text(&caption(if paused { "Sprites (paused)" } else { "Sprites" }, connection));
        let size = unsafe { GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForSystem()) }.max(16);
        data.hIcon = fox(size as usize, paused);
        data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        unsafe {
            if !data.hIcon.is_null()
                && (Shell_NotifyIconW(NIM_MODIFY, &data) != 0 || Shell_NotifyIconW(NIM_ADD, &data) != 0)
                && Shell_NotifyIconW(NIM_SETVERSION, &data) != 0
            {
                KillTimer(self.hwnd, RETRY);
            } else {
                SetTimer(self.hwnd, RETRY, 3000, None);
            }
            if !data.hIcon.is_null() {
                DestroyIcon(data.hIcon);
            }
        }
    }

    pub(super) fn menu_point(&self, message: &MSG) -> Option<POINT> {
        if message.hwnd != self.hwnd {
            return None;
        }
        if message.message == WM_TIMER && message.wParam == RETRY {
            self.refresh();
        }
        if message.message != MENU {
            return None;
        }
        let id =
            NOTIFYICONIDENTIFIER { cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32, hWnd: self.hwnd, uID: ICON, ..Default::default() };
        let mut bounds = RECT::default();
        if unsafe { Shell_NotifyIconGetRect(&id, &mut bounds) } == 0 {
            Some(POINT { x: (bounds.left + bounds.right) / 2, y: bounds.top })
        } else {
            Some(message.pt)
        }
    }

    pub(super) fn dismiss(&self) {
        unsafe { Shell_NotifyIconW(NIM_SETFOCUS, &self.data()) };
    }
}

unsafe extern "system" fn activate_settings(hwnd: HWND, pid: LPARAM) -> i32 {
    let mut owner = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut owner);
        if owner == pid as u32 && IsWindowVisible(hwnd) != 0 && GetWindow(hwnd, GW_OWNER).is_null() {
            if IsIconic(hwnd) != 0 {
                ShowWindow(hwnd, SW_RESTORE);
            }
            SetForegroundWindow(GetLastActivePopup(hwnd));
            return 0;
        }
    }
    1
}

impl Drop for Tray {
    fn drop(&mut self) {
        unsafe {
            Shell_NotifyIconW(NIM_DELETE, &self.data());
            DestroyWindow(self.hwnd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Graphics::Gdi::*;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;

    fn read_icon(icon: HICON, size: usize) -> Vec<u32> {
        assert!(!icon.is_null());
        let mut info = ICONINFO::default();
        let mut pixels = vec![0; size * size];
        let mut bitmap = BITMAPINFO::default();
        bitmap.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        bitmap.bmiHeader.biWidth = size as i32;
        bitmap.bmiHeader.biHeight = -(size as i32);
        bitmap.bmiHeader.biPlanes = 1;
        bitmap.bmiHeader.biBitCount = 32;
        unsafe {
            assert_ne!(GetIconInfo(icon, &mut info), 0);
            let dc = CreateCompatibleDC(null_mut());
            let height = GetDIBits(dc, info.hbmColor, 0, size as u32, pixels.as_mut_ptr().cast(), &mut bitmap, DIB_RGB_COLORS);
            DeleteDC(dc);
            DeleteObject(info.hbmColor);
            DeleteObject(info.hbmMask);
            DestroyIcon(icon);
            assert_eq!(height, size as i32);
        }
        pixels
    }

    #[test]
    fn a_wake_survives_later_display_and_window_notifications() {
        unsafe {
            window_proc(null_mut(), WM_DISPLAYCHANGE, 32, 0);
            assert_eq!(Change::take(), Change::Displays);
            window_proc(null_mut(), WM_POWERBROADCAST, PBT_APMRESUMEAUTOMATIC as usize, 0);
            window_proc(null_mut(), WM_SETTINGCHANGE, SPI_SETWORKAREA as usize, 0);
        }
        Change::Windows.request();
        assert_eq!(Change::take(), Change::Resume);
        assert_eq!(Change::take(), Change::None);
    }

    #[test]
    fn windows_extracts_the_same_portraits_as_the_library_without_resampling() {
        let module = unsafe { GetModuleHandleW(null()) };
        let app = sprites_windows::icon::application;
        for size in [16, 20, 24, 28, 32, 40, 48, 64, 96, 128, 160, 256] {
            let embedded = unsafe { LoadImageW(module, 1 as _, IMAGE_ICON, size as i32, size as i32, 0) };
            assert_eq!(read_icon(embedded, size), read_icon(app(size), size), "resource at {size}px");
        }
        let native = read_icon(app(32), 32);
        let large = read_icon(app(256), 256);
        assert_eq!(native[16 * 32 + 7], 0xffffffff);
        assert_eq!(native[26 * 32 + 16], 0xff35d6bd);
        for (i, pixel) in large.iter().enumerate() {
            assert_eq!(*pixel, native[i / 256 / 8 * 32 + i % 256 / 8]);
        }
    }

    #[test]
    fn library_uses_both_system_icon_sizes() {
        use super::super::Browser;
        use crate::collection::Library;
        let browser = Browser::new(&Library::default(), true, |_, _| Ok(())).unwrap();
        unsafe {
            let dpi = windows_sys::Win32::UI::HiDpi::GetDpiForWindow(browser.hwnd);
            for (kind, metric) in [(ICON_SMALL, SM_CXSMICON), (ICON_BIG, SM_CXICON)] {
                let icon = SendMessageW(browser.hwnd, WM_GETICON, kind as usize, 0) as HICON;
                let size = GetSystemMetricsForDpi(metric, dpi).max(16) as usize;
                let expected = sprites_windows::icon::application(size);
                assert_eq!(read_icon(CopyIcon(icon), size), read_icon(expected, size));
            }
        }
    }

    #[test]
    fn tray_portrait_has_clear_corners_and_closes_its_eyes_when_paused() {
        for size in [16, 20, 24, 32] {
            let awake = read_icon(fox(size, false), size);
            let sleeping = read_icon(fox(size, true), size);
            let (width, eye, scarf) = if size < 24 { (16, (5, 8), (7, 14)) } else { (24, (6, 12), (11, 21)) };
            let margin = (size - width) / 2;
            let pixel = |(x, y)| (margin + y) * size + margin + x;
            assert_eq!(awake[0], 0);
            assert_eq!(awake[pixel(scarf)], 0xff35d6bd);
            assert_eq!(awake[pixel(eye)], 0xffffffff);
            assert_eq!(sleeping[pixel(eye)], 0xff281d36);
        }
    }
}
