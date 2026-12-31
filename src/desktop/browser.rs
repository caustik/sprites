//! The modeless Sprites window. Both pages share the same desktop surface,
//! including while Windows runs a nested move or resize loop.

pub(super) mod paint;
mod pickup;
mod settings;

use super::{Command, Connection, drop_files, tray};
use crate::Pack;
use crate::catalog::Catalog;
use crate::collection::{Library, Pick, Worker};
use anyhow::{Result, ensure};
use image::RgbaImage;
pub(super) use settings::Settings;
use sprites::Preview;
use sprites_windows::icon::WindowIcons;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io;
use std::ops::Range;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::rc::Rc;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{ERROR_CLASS_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::{
    CDDS_PREPAINT, CDRF_SKIPDEFAULT, DRAWITEMSTRUCT, EM_LIMITTEXT, EM_SETSEL, NM_CUSTOMDRAW, NMCUSTOMDRAW, NMHDR, ODA_FOCUS, ODA_SELECT,
    SetScrollInfo, TB_ENDTRACK, WM_MOUSELEAVE,
};
use windows_sys::Win32::UI::HiDpi::{GetDpiForSystem, GetDpiForWindow};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::w;

const CLASS: *const u16 = w!("Sprites.Browser");
const GRID_CLASS: *const u16 = w!("Sprites.Browser.Grid");
const ACTION: u32 = WM_APP + 6;
const PREVIEWS: usize = 1;
const MOTION: usize = 2;
const SEARCH: usize = 10;
const SOURCES: usize = 11;
const ADD: usize = 12;
const REFRESH: usize = 13;
const FORGET: usize = 14;
const SURPRISE: usize = 15;
const GRID: usize = 16;
const ISSUES: usize = 18;
const REPORT: usize = 19;
const CLEAR: usize = 20;
const MODE: usize = 21;
const LIBRARY: usize = 22;
const SETTINGS: usize = 23;
const OPEN: usize = 24;
const STATUS: usize = 25;
const EXIT: usize = 26;
const AUTO_MOVE: usize = 27;
const ON_TOP: usize = 28;
const SHADOWS: usize = 29;
const LIMIT: usize = 30;
const GRAVITY: usize = 31;
const EDGES: usize = GRAVITY + 3;
const LAST_EDGE: usize = EDGES + 2;
const NETWORK: usize = LAST_EDGE + 1;
const EXPLORER: usize = NETWORK + 1;
const CARD: usize = 100;
const CAPTION: i32 = 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Page {
    Library,
    Settings,
}

enum Shortcut {
    Activate(usize),
    Focus(usize),
    Card(usize),
    Scroll(i32),
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn px(value: i32, dpi: i32) -> i32 {
    (value * dpi + value.signum() * 48) / 96
}

#[derive(Clone, Copy)]
struct Layout {
    dpi: i32,
    width: i32,
    height: i32,
    columns: usize,
    step: i32,
    single: bool,
}

impl Layout {
    const SIDE: i32 = 202;
    const X: i32 = Self::SIDE + 24;
    const Y: i32 = 128;
    const FOOTER: i32 = 66;
    const GAP: i32 = 12;
    const LINE: i32 = 36;

    fn read(hwnd: HWND, single: bool, count: usize) -> Self {
        let mut rect = RECT::default();
        let dpi = unsafe { GetDpiForWindow(hwnd) as i32 }.max(96);
        unsafe { GetClientRect(hwnd, &mut rect) };
        Self::new(rect.right * 96 / dpi, rect.bottom * 96 / dpi, dpi, single, count)
    }

    fn new(width: i32, height: i32, dpi: i32, single: bool, count: usize) -> Self {
        let columns = if single { 1 } else { ((width - Self::X - 12) / 178).max(1) as usize };
        let available = (height - Self::Y - Self::FOOTER).max(1);
        let step = if single { 1 } else { (available + Self::GAP).min(if count <= columns || available < 190 { 213 } else { 166 }) };
        Self { width, height, dpi, columns, step, single }
    }

    // Scroll in logical pixels in the grid and by character in single view.
    fn extent(self) -> i32 {
        if self.single { 1 } else { (self.height - Self::Y - Self::FOOTER).max(1) }
    }

    fn gap(self) -> i32 {
        if self.single { 0 } else { Self::GAP }
    }

    fn top(self, index: usize) -> i32 {
        (index / self.columns) as i32 * self.step
    }

    fn limit(self, count: usize) -> i32 {
        (count.div_ceil(self.columns) as i32 * self.step - self.gap() - self.extent()).max(0)
    }

    fn visible(self, offset: i32, count: usize) -> Range<usize> {
        let first = (offset + self.gap()) / self.step;
        let last = (offset + self.extent() - 1) / self.step;
        first as usize * self.columns..((last + 1) as usize * self.columns).min(count)
    }

    fn reveal(self, offset: i32, index: usize) -> i32 {
        let top = self.top(index);
        offset.clamp(top + self.step - self.gap() - self.extent(), top)
    }

    fn card(self, width: i32, index: usize, offset: i32) -> RECT {
        let gap = px(Self::GAP, self.dpi);
        let column = (index % self.columns) as i32;
        let stride = |i| i * (width + gap) / self.columns as i32;
        let top = px(self.top(index) - offset, self.dpi);
        let height = if self.single { self.height - Self::Y - Self::FOOTER } else { self.step - Self::GAP };
        RECT { left: stride(column), top, right: stride(column + 1) - gap, bottom: top + px(height, self.dpi) }
    }

    fn compact(self) -> bool {
        self.width < 758
    }

    fn source_height(self) -> i32 {
        if self.height < 430 { 33 } else { 39 }
    }

    fn source_top(self) -> i32 {
        if self.height < 430 { 165 } else { 194 }
    }

    fn source_rows(self, count: usize) -> i32 {
        ((self.height - self.source_top() - 137) / self.source_height()).clamp(1, (count as i32).max(1))
    }

    fn bounds(self, id: usize, groups: usize) -> [i32; 4] {
        let [x, y, width, height] = self.logical(id, groups);
        let scale = |n| px(n, self.dpi);
        [scale(x), scale(y), scale(x + width) - scale(x), scale(y + height) - scale(y)]
    }

    fn logical(self, id: usize, groups: usize) -> [i32; 4] {
        let (w, h, x) = (self.width, self.height, Self::X);
        let list = self.source_rows(groups) * self.source_height();
        let row = self.source_height();
        match id {
            LIBRARY => [12, self.source_top() - 2 * row - 43, Self::SIDE - 24, row],
            SETTINGS => [12, self.source_top() - row - 41, Self::SIDE - 24, row],
            SOURCES => [12, self.source_top(), Self::SIDE - 24, list],
            ADD => [12, self.source_top() + list + 3, Self::SIDE - 24, row],
            STATUS => [12, h - 83, Self::SIDE - 24, 34],
            EXIT => [12, h - 43, Self::SIDE - 24, 38],
            OPEN if self.compact() => [w - 313, 20, 99, 36],
            MODE if self.compact() => [w - 208, 20, 84, 36],
            SURPRISE if self.compact() => [w - 118, 20, 94, 36],
            OPEN => [w - 390, 20, 120, 36],
            SURPRISE => [w - 154, 20, 130, 36],
            MODE => [w - 262, 20, 100, 36],
            AUTO_MOVE..=EXPLORER => self.settings_bounds(id),
            SEARCH => [x + 104, 79, w - x - 169, 22],
            CLEAR => [w - 58, 76, 28, 28],
            REFRESH => [x, h - 46, 76, 32],
            FORGET => [x + 80, h - 46, 96, 32],
            ISSUES => [w - 126, 75, 98, 30],
            REPORT => [x + 14, Self::Y + 12, w - x - 52, h - Self::Y - 98],
            GRID => [x, Self::Y, w - x - 24, h - Self::Y - Self::FOOTER],
            _ => unreachable!(),
        }
    }
}

struct Tile {
    result: Arc<OnceLock<Option<Preview>>>,
    image: Option<Arc<RgbaImage>>,
}

struct View {
    layout: Layout,
    fonts: paint::Fonts,
    catalog: Catalog,
    scope: Option<usize>,
    query: String,
    offset: i32,
    tiles: HashMap<usize, Tile>,
    report: bool,
    page: Page,
    settings: Settings,
    hover: usize,
    pickup: Option<pickup::Pickup>,
}

impl View {
    fn range(&self) -> Range<usize> {
        if self.page == Page::Settings || self.report {
            return 0..0;
        }
        self.layout.visible(self.offset, self.catalog.cards.len())
    }

    // Keep keyboard actions on complete rows whenever one fits.
    fn focus_range(&self) -> Range<usize> {
        let layout = self.layout;
        let first = (self.offset + layout.step - 1) / layout.step;
        let end = (self.offset + layout.extent() + layout.gap()) / layout.step;
        let full = first as usize * layout.columns..(end as usize * layout.columns).min(self.catalog.cards.len());
        if full.is_empty() { self.range() } else { full }
    }

    fn card_width(&self, client_width: i32) -> i32 {
        let scroll = self.layout.limit(self.catalog.cards.len()) > 0;
        client_width - if scroll { px(8, self.layout.dpi) } else { 0 }
    }

    fn update_tiles(&mut self, worker: &Worker<Pack, Option<Preview>>) -> Result<bool> {
        self.offset = self.offset.clamp(0, self.layout.limit(self.catalog.cards.len()));
        let range = self.range();
        let previous = self.tiles.len();
        // Removing a tile also cancels its queued work.
        self.tiles.retain(|index, _| range.contains(index));
        if self.tiles.len() == previous && previous == range.len() {
            return Ok(false);
        }
        for index in range {
            if let std::collections::hash_map::Entry::Vacant(tile) = self.tiles.entry(index) {
                let result = worker.submit(self.catalog.cards[index].pack.clone())?;
                tile.insert(Tile { result, image: None });
            }
        }
        Ok(true)
    }

    fn group(&self) -> Option<&crate::catalog::Group> {
        self.scope.and_then(|id| self.catalog.groups.get(id))
    }

    fn total(&self) -> usize {
        self.catalog.groups.iter().filter_map(|g| g.count).sum()
    }

    fn local(&self) -> bool {
        self.scope.is_some_and(|id| id != 0)
    }

    fn invite(&self, index: usize) -> Option<Command> {
        if !self.settings.room || self.report {
            return None;
        }
        let card = self.catalog.cards.get(self.range().nth(index)?)?;
        Some(Command::Invite(card.pick))
    }
}

fn paint_client(hwnd: HWND, message: u32, wp: WPARAM, browser: Option<&Browser>) -> LRESULT {
    let mut info = PAINTSTRUCT::default();
    let dc = if message == WM_PAINT { unsafe { BeginPaint(hwnd, &mut info) } } else { wp as HDC };
    if let Some(browser) = browser
        && let Ok(view) = browser.view.try_borrow()
    {
        if hwnd == browser.hwnd {
            paint::background(&view, dc, browser.limit());
        } else {
            let mut rect = RECT::default();
            unsafe { GetClientRect(hwnd, &mut rect) };
            paint::grid(&view, dc, rect);
        }
    }
    if message == WM_PAINT {
        unsafe { EndPaint(hwnd, &info) };
    }
    0
}

// Native buttons still own focus, keyboard navigation and accessibility.
// Draw their shared viewport in one pass, including the gaps between rows.
unsafe extern "system" fn grid_proc(hwnd: HWND, message: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let owner = GetParent(hwnd);
        match message {
            WM_COMMAND | WM_VSCROLL => SendMessageW(owner, message, wp, lp),
            WM_ERASEBKGND => 1,
            WM_CTLCOLORBTN => GetStockObject(NULL_BRUSH) as LRESULT,
            WM_DRAWITEM => {
                if (*(lp as *const DRAWITEMSTRUCT)).itemAction & (ODA_FOCUS | ODA_SELECT) != 0 {
                    InvalidateRect(hwnd, null(), 0);
                }
                1
            }
            WM_PAINT | WM_PRINTCLIENT => {
                let ptr = GetWindowLongPtrW(owner, GWLP_USERDATA) as *const Browser;
                paint_client(hwnd, message, wp, ptr.as_ref())
            }
            _ => DefWindowProcW(hwnd, message, wp, lp),
        }
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, message: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // The session owns a stable allocation until Drop clears GWLP_USERDATA.
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const Browser;
    let browser = unsafe { ptr.as_ref() };
    if let Some(browser) = browser
        && (matches!(message, WM_CANCELMODE | WM_CAPTURECHANGED | WM_CLOSE | WM_SIZE) || message == WM_ACTIVATEAPP && wp == 0)
    {
        browser.cancel_pickup();
    }
    match message {
        WM_DROPFILES => {
            let paths = unsafe { drop_files::receive(wp as _) };
            if let Some(browser) = browser {
                browser.cancel_pickup();
                browser.drops.borrow_mut().push_back(paths);
            }
            0
        }
        WM_ENTERSIZEMOVE => unsafe {
            SetTimer(hwnd, MOTION, 16, None);
            0
        },
        WM_WINDOWPOSCHANGED | WM_EXITSIZEMOVE | WM_DESTROY => {
            if let Some(browser) = browser {
                browser.moved.set(true);
            }
            if message == WM_EXITSIZEMOVE {
                unsafe { KillTimer(hwnd, MOTION) };
            }
            // The desktop hooks skip our process. Windows may consume posted
            // messages during a move, so refresh once more on leaving that loop.
            super::surfaces::Change::Windows.request();
            unsafe { DefWindowProcW(hwnd, message, wp, lp) }
        }
        WM_CLOSE => unsafe {
            PostMessageW(hwnd, ACTION, 0, 0);
            0
        },
        WM_HSCROLL if lp != 0 && lp as HWND == unsafe { GetDlgItem(hwnd, LIMIT as i32) } => {
            // Preview the number throughout a drag. Save once on release.
            unsafe {
                InvalidateRect(hwnd, null(), 0);
                if wp as u16 == TB_ENDTRACK as u16 {
                    PostMessageW(hwnd, ACTION, LIMIT, 0);
                }
            }
            0
        }
        WM_NOTIFY if lp != 0 => {
            let header = unsafe { &*(lp as *const NMHDR) };
            if header.idFrom == LIMIT
                && header.code == NM_CUSTOMDRAW
                && let Some(view) = browser.and_then(|b| b.view.try_borrow().ok())
            {
                let draw = unsafe { &*(lp as *const NMCUSTOMDRAW) };
                if draw.dwDrawStage == CDDS_PREPAINT {
                    paint::slider(&view, draw);
                    return CDRF_SKIPDEFAULT as LRESULT;
                }
            }
            0
        }
        WM_COMMAND => {
            let id = wp & 0xffff;
            let code = (wp >> 16) as u32;
            let notify = match id {
                SEARCH => code == EN_CHANGE,
                SOURCES => code == LBN_SELCHANGE,
                _ => code == BN_CLICKED,
            };
            if notify {
                unsafe { PostMessageW(hwnd, ACTION, id, 0) };
            }
            0
        }
        // Windows runs its own message loop during sizing and thumb tracking.
        // A posted layout request can be consumed there before the session sees it.
        WM_SIZE | WM_VSCROLL => {
            if let Some(browser) = browser
                && unsafe { IsIconic(hwnd) } == 0
                && browser.view.try_borrow_mut().is_ok()
            {
                let result = if message == WM_SIZE { browser.arrange() } else { browser.scroll(wp) };
                if let Err(error) = result {
                    browser.error.set(Some(error));
                }
            }
            0
        }
        WM_TIMER if wp == MOTION => {
            if let Some(browser) = browser
                && let Err(error) = (browser.motion)(hwnd, browser.moved.replace(false))
            {
                unsafe { KillTimer(hwnd, MOTION) };
                browser.error.set(Some(error));
            }
            0
        }
        WM_TIMER if wp == PREVIEWS => {
            if let Some(browser) = browser
                && browser.view.try_borrow_mut().is_ok()
                && let Err(error) = browser.animate()
            {
                browser.error.set(Some(error));
            }
            0
        }
        WM_DPICHANGED => unsafe {
            let rect = &*(lp as *const RECT);
            SetWindowPos(
                hwnd,
                null_mut(),
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
                SWP_NOACTIVATE | SWP_NOZORDER,
            );
            if let Some(browser) = browser {
                let dpi = GetDpiForWindow(hwnd);
                browser.icons.set(WindowIcons::attach(hwnd, dpi));
                if browser.view.try_borrow().is_ok_and(|v| v.layout.dpi != dpi as i32) {
                    SendMessageW(hwnd, WM_SIZE, 0, 0);
                }
            }
            0
        },
        WM_GETMINMAXINFO => unsafe {
            let min = &mut (*(lp as *mut MINMAXINFO)).ptMinTrackSize;
            let dpi = GetDpiForWindow(hwnd).max(96) as i32;
            min.x = px(654, dpi);
            min.y = px(413, dpi);
            0
        },
        WM_ERASEBKGND => 1,
        WM_CTLCOLORLISTBOX => paint::sidebar_brush(wp as HDC) as LRESULT,
        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT => unsafe {
            SetTextColor(wp as HDC, 0x3d2224);
            SetBkColor(wp as HDC, 0xffffff);
            GetStockObject(WHITE_BRUSH) as LRESULT
        },
        WM_PAINT | WM_PRINTCLIENT => paint_client(hwnd, message, wp, browser),
        WM_DRAWITEM => {
            if let Some(view) = browser.and_then(|b| b.view.try_borrow().ok()) {
                paint::control(&view, unsafe { &*(lp as *const DRAWITEMSTRUCT) });
            }
            1
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wp, lp) },
    }
}

pub(super) struct Browser {
    pub(super) hwnd: HWND,
    icons: Cell<WindowIcons>,
    motion: Box<dyn Fn(HWND, bool) -> Result<()>>,
    moved: Cell<bool>,
    view: RefCell<View>,
    worker: Worker<Pack, Option<Preview>>,
    opened: Instant,
    wheel: Cell<i32>,
    drops: RefCell<drop_files::Queue>,
    error: Cell<Option<anyhow::Error>>,
}

impl Drop for Browser {
    fn drop(&mut self) {
        self.cancel_pickup();
        unsafe {
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            DestroyWindow(self.hwnd);
        }
    }
}

impl Browser {
    pub(super) fn new(library: &Library, settings: Settings, motion: impl Fn(HWND, bool) -> Result<()> + 'static) -> Result<Rc<Self>> {
        let worker = Worker::start("sprite previews", |pack: Pack, _| pack.load().ok().map(|s| s.preview()))?;
        let module = unsafe { GetModuleHandleW(null()) };
        for (name, proc) in [(CLASS, window_proc as _), (GRID_CLASS, grid_proc as _)] {
            let class = WNDCLASSW {
                lpfnWndProc: Some(proc),
                hInstance: module,
                lpszClassName: name,
                hCursor: unsafe { LoadCursorW(null_mut(), IDC_ARROW) },
                ..Default::default()
            };
            if unsafe { RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS } {
                return Err(io::Error::last_os_error().into());
            }
        }
        let area = super::work_area()?;
        let dpi = unsafe { GetDpiForSystem() } as i32;
        let width = px(872, dpi).min(area.right - area.left);
        let height = px(553, dpi).min(area.bottom - area.top);
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_CONTROLPARENT | WS_EX_ACCEPTFILES,
                CLASS,
                w!("Sprites"),
                WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
                area.left + (area.right - area.left - width) / 2,
                area.top + (area.bottom - area.top - height) / 2,
                width,
                height,
                null_mut(),
                null_mut(),
                module,
                null(),
            )
        };
        if hwnd.is_null() {
            return Err(io::Error::last_os_error().into());
        }
        let catalog = Catalog::read(library, None, "");
        let layout = Layout::read(hwnd, false, catalog.cards.len());
        let view = View {
            layout,
            fonts: paint::Fonts::new(layout.dpi),
            catalog,
            scope: None,
            query: String::new(),
            offset: 0,
            tiles: HashMap::new(),
            report: false,
            page: Page::Library,
            settings,
            hover: 0,
            pickup: None,
        };
        let browser = Rc::new(Self {
            hwnd,
            icons: Cell::new(unsafe { WindowIcons::attach(hwnd, layout.dpi as u32) }),
            motion: Box::new(motion),
            moved: Cell::new(true),
            view: RefCell::new(view),
            worker,
            opened: Instant::now(),
            wheel: Cell::default(),
            drops: RefCell::default(),
            error: Cell::default(),
        });
        let create = |id, class, name: &str, style| browser.create(id, class, name, style);
        create(LIBRARY, w!("BUTTON"), "Library", BS_OWNERDRAW as u32)?;
        create(SETTINGS, w!("BUTTON"), "Settings", BS_OWNERDRAW as u32)?;
        for id in AUTO_MOVE..=NETWORK {
            if id == LIMIT {
                browser.create_slider(settings.limit)?;
            } else {
                create(id, w!("BUTTON"), "", BS_OWNERDRAW as u32)?;
            }
        }
        create(EXPLORER, w!("BUTTON"), "Configure File Explorer…", BS_OWNERDRAW as u32)?;
        let search = create(SEARCH, w!("EDIT"), "", ES_AUTOHSCROLL as u32)?;
        unsafe {
            SendMessageW(search, EM_LIMITTEXT, 256, 0);
        }
        create(SOURCES, w!("LISTBOX"), "", WS_VSCROLL | (LBS_OWNERDRAWFIXED | LBS_HASSTRINGS | LBS_NOTIFY | LBS_NOINTEGRALHEIGHT) as u32)?;
        create(REPORT, w!("EDIT"), "", WS_VSCROLL | (ES_MULTILINE | ES_READONLY) as u32)?;
        for (id, label) in [
            (ADD, "Add folder…"),
            (OPEN, "Open sprites…"),
            (MODE, "Single view"),
            (SURPRISE, "Surprise me"),
            (CLEAR, "Clear search"),
            (ISSUES, "Show skipped sprites"),
            (REFRESH, "Refresh"),
            (FORGET, "Forget folder"),
        ] {
            create(id, w!("BUTTON"), label, BS_OWNERDRAW as u32)?;
        }
        create(GRID, GRID_CLASS, "", WS_VSCROLL)?;
        create(STATUS, w!("BUTTON"), "", BS_OWNERDRAW as u32)?;
        create(EXIT, w!("BUTTON"), "Exit Sprites", BS_OWNERDRAW as u32)?;
        browser.sync_settings();
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, Rc::as_ptr(&browser) as isize) };
        browser.sources();
        browser.arrange()?;
        Ok(browser)
    }

    fn parent(&self, id: usize) -> HWND {
        if id >= CARD { unsafe { GetDlgItem(self.hwnd, GRID as i32) } } else { self.hwnd }
    }

    fn create(&self, id: usize, class: *const u16, name: &str, style: u32) -> Result<HWND> {
        let (ex, tab) = if id == GRID { (WS_EX_CONTROLPARENT, 0) } else { (0, WS_TABSTOP) };
        let hwnd = unsafe {
            CreateWindowExW(
                ex,
                class,
                wide(name).as_ptr(),
                WS_CHILD | tab | style,
                0,
                0,
                0,
                0,
                self.parent(id),
                id as HMENU,
                GetModuleHandleW(null()),
                null(),
            )
        };
        ensure!(!hwnd.is_null(), "Could not create Sprites control {id}");
        // Tab order follows sibling order. Append new cards in reading order.
        unsafe { SetWindowPos(hwnd, HWND_BOTTOM, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
        Ok(hwnd)
    }

    fn child(&self, id: usize) -> HWND {
        unsafe { GetDlgItem(self.parent(id), id as i32) }
    }

    // Tab and arrow navigation are handled here, outside the Windows dialog loop.
    fn focus_cues(&self, action: u32) {
        let change = (UISF_HIDEFOCUS << 16) | action;
        unsafe { SendMessageW(self.hwnd, WM_CHANGEUISTATE, change as usize, 0) };
    }

    pub(super) fn show(&self, page: Page) -> Result<()> {
        self.focus_cues(UIS_INITIALIZE);
        self.switch(page)?;
        unsafe {
            ShowWindow(self.hwnd, if IsIconic(self.hwnd) != 0 { SW_RESTORE } else { SW_SHOW });
            SetForegroundWindow(self.hwnd);
            let focus = match page {
                Page::Settings => AUTO_MOVE,
                Page::Library if self.view.borrow().report => REPORT,
                Page::Library => SEARCH,
            };
            SetFocus(self.child(focus));
            if focus == SEARCH {
                SendMessageW(self.child(SEARCH), EM_SETSEL, 0, -1);
            }
        }
        Ok(())
    }

    fn switch(&self, page: Page) -> Result<()> {
        if self.view.borrow().page != page {
            self.cancel_pickup();
            self.view.borrow_mut().page = page;
            self.sources();
            self.arrange()?;
        }
        Ok(())
    }

    pub(super) fn owns(&self, hwnd: HWND) -> bool {
        hwnd == self.hwnd || unsafe { IsChild(self.hwnd, hwnd) != 0 }
    }

    pub(super) fn take_drop(&self) -> Option<Result<drop_files::Selection>> {
        let paths = self.drops.borrow_mut().pop_front()?;
        Some(paths.and_then(drop_files::Selection::read))
    }

    pub(super) fn add_folders(&self, library: &mut Library, folders: Vec<PathBuf>) -> Result<()> {
        let mut first = None;
        for folder in folders {
            let id = library.add(folder)?;
            first.get_or_insert(id);
        }
        self.select(library, first)
    }

    fn sources(&self) {
        let view = self.view.borrow();
        let list = self.child(SOURCES);
        unsafe {
            SendMessageW(list, LB_RESETCONTENT, 0, 0);
            for group in &view.catalog.groups {
                SendMessageW(list, LB_ADDSTRING, 0, wide(&group.label).as_ptr() as isize);
            }
            let selection = view.scope.filter(|_| view.page == Page::Library);
            SendMessageW(list, LB_SETCURSEL, selection.unwrap_or(usize::MAX), 0);
        }
    }

    pub(super) fn select(&self, library: &Library, scope: Option<usize>) -> Result<()> {
        {
            let mut view = self.view.borrow_mut();
            view.page = Page::Library;
            view.scope = scope;
            view.offset = 0;
            view.query.clear();
            view.report = false;
        }
        unsafe { SetWindowTextW(self.child(SEARCH), w!("")) };
        self.reload(library)
    }

    pub(super) fn reload(&self, library: &Library) -> Result<()> {
        self.cancel_pickup();
        self.wheel.set(0);
        {
            let mut view = self.view.borrow_mut();
            view.catalog = Catalog::read(library, view.scope, &view.query);
            view.report &= !view.catalog.issues.is_empty();
            view.tiles.clear();
        }
        self.sources();
        self.arrange()
    }

    fn card_index(&self, hwnd: HWND) -> Option<usize> {
        if !self.owns(hwnd) {
            return None;
        }
        let slot = (unsafe { GetDlgCtrlID(hwnd) } as usize).checked_sub(CARD)?;
        let v = self.view.borrow();
        v.range().nth(slot).filter(|index| v.tiles.contains_key(index))
    }

    fn arrange(&self) -> Result<()> {
        let focus = self.card_index(unsafe { GetFocus() });
        {
            let mut v = self.view.borrow_mut();
            let layout = Layout::read(self.hwnd, v.layout.single, v.catalog.cards.len());
            if v.layout.dpi != layout.dpi {
                v.fonts = paint::Fonts::new(layout.dpi);
            }
            if v.layout.columns != layout.columns || v.layout.step != layout.step {
                let anchor = v.layout.visible(v.offset, v.catalog.cards.len()).start;
                v.offset = layout.top(anchor) + v.offset - v.layout.top(anchor);
            }
            v.layout = layout;
            if let Some(index) = focus {
                v.offset = layout.reveal(v.offset, index);
            }
        }
        let v = self.view.borrow();
        let layout = v.layout;
        let library = v.page == Page::Library;
        let issues = library && !v.catalog.issues.is_empty();
        let place = |id, visible, enabled| unsafe {
            let hwnd = self.child(id);
            if visible {
                let [mut x, y, mut width, height] = layout.bounds(id, v.catalog.groups.len());
                if issues {
                    if id == SEARCH {
                        width -= px(107, layout.dpi);
                    }
                    if id == CLEAR {
                        x -= px(107, layout.dpi);
                    }
                }
                SetWindowPos(hwnd, null_mut(), x, y, width, height, SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW);
                EnableWindow(hwnd, enabled as i32);
                InvalidateRect(hwnd, null(), 0);
            } else {
                ShowWindow(hwnd, SW_HIDE);
            }
        };
        unsafe {
            for id in [SEARCH, REPORT, SOURCES] {
                SendMessageW(self.child(id), WM_SETFONT, v.fonts.body as usize, 1);
            }
            SendMessageW(self.child(SOURCES), LB_SETITEMHEIGHT, 0, px(layout.source_height(), layout.dpi) as isize);
            if library && v.report {
                SetWindowTextW(self.child(REPORT), wide(&v.catalog.issues.join("\r\n")).as_ptr());
            }
        }
        for id in [LIBRARY, SETTINGS, SOURCES, ADD, STATUS, EXIT] {
            place(id, true, true);
        }
        for id in AUTO_MOVE..=EXPLORER {
            place(id, !library, true);
        }
        place(OPEN, library, v.settings.room);
        place(SEARCH, library && !v.report, true);
        place(CLEAR, library && !v.query.is_empty() && !v.report, true);
        place(REFRESH, library && v.local(), v.group().is_some_and(|g| g.missing || g.count.is_some()));
        place(FORGET, library && v.local(), true);
        place(SURPRISE, library, v.settings.room && !v.catalog.cards.is_empty() && !v.report);
        place(MODE, library && !v.report, v.layout.single || !v.catalog.cards.is_empty());
        place(ISSUES, issues, true);
        place(REPORT, library && v.report, true);
        place(GRID, library && !v.report && !v.catalog.cards.is_empty(), true);
        unsafe { InvalidateRect(self.hwnd, null(), 0) };
        drop(v);
        if !library {
            unsafe { KillTimer(self.hwnd, PREVIEWS) };
            return Ok(());
        }
        self.show_cards(focus)
    }

    fn show_cards(&self, focus: Option<usize>) -> Result<()> {
        let relabel = {
            let mut v = self.view.borrow_mut();
            if v.hover >= CARD {
                v.hover = 0;
            }
            v.update_tiles(&self.worker)?
        };
        let v = self.view.borrow();
        let grid = self.child(GRID);
        let layout = v.layout;
        let range = v.range();
        let limit = layout.limit(v.catalog.cards.len());
        let info = SCROLLINFO {
            cbSize: size_of::<SCROLLINFO>() as u32,
            fMask: SIF_RANGE | SIF_PAGE | SIF_POS,
            nMax: limit + layout.extent() - 1,
            nPage: layout.extent() as u32,
            nPos: v.offset,
            ..Default::default()
        };
        let mut rect = RECT::default();
        unsafe {
            SetScrollInfo(grid, SB_VERT, &info, 1);
            GetClientRect(grid, &mut rect);
        }
        let width = v.card_width(rect.right);
        let flags = SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOREDRAW | SWP_NOCOPYBITS;
        for (slot, index) in range.clone().enumerate() {
            let id = CARD + slot;
            let mut button = self.child(id);
            if button.is_null() {
                button = self.create(id, w!("BUTTON"), "", BS_OWNERDRAW as u32)?;
            }
            let RECT { left, top, right, bottom } = layout.card(width, index, v.offset);
            unsafe {
                EnableWindow(button, v.settings.room as i32);
                if relabel {
                    let card = &v.catalog.cards[index];
                    SetWindowTextW(button, wide(&format!("Invite {} from {}", card.name, card.source)).as_ptr());
                }
                SetWindowPos(button, null_mut(), left, top, right - left, bottom - top, flags | SWP_SHOWWINDOW);
            }
        }
        for slot in range.len().. {
            let button = self.child(CARD + slot);
            if button.is_null() {
                break;
            }
            unsafe { SetWindowPos(button, null_mut(), 0, 0, 0, 0, flags | SWP_HIDEWINDOW | SWP_NOMOVE | SWP_NOSIZE) };
        }
        if let Some(index) = focus
            && !range.is_empty()
            && v.settings.room
        {
            let full = v.focus_range();
            let index = index.clamp(full.start, full.end - 1);
            unsafe { SetFocus(self.child(CARD + index - range.start)) };
        }
        unsafe { InvalidateRect(grid, null(), 0) };
        drop(v);
        self.animate()
    }

    fn toggle_view(&self, slot: Option<usize>) -> Result<()> {
        self.wheel.set(0);
        let index = {
            let mut v = self.view.borrow_mut();
            let index = slot.map_or_else(|| v.focus_range().start, |slot| v.range().start + slot);
            v.layout = Layout::read(self.hwnd, !v.layout.single, v.catalog.cards.len());
            v.offset = v.layout.top(index);
            if v.layout.single {
                v.tiles.clear();
            }
            index
        };
        self.arrange()?;
        let range = self.view.borrow().range();
        if range.contains(&index) && unsafe { IsWindowVisible(self.hwnd) } != 0 {
            unsafe { SetFocus(self.child(CARD + index - range.start)) };
        }
        Ok(())
    }

    // Grow only on first opening a large preview. User resizes still win.
    fn fit(&self, layout: Layout, (w, h): (u32, u32)) {
        let mut rect = RECT::default();
        unsafe { GetClientRect(self.child(CARD), &mut rect) };
        let (width, height) = (rect.right, rect.bottom);
        let dx = (w as i32 + px(8, layout.dpi) - width).max(0);
        let dy = (h as i32 + px(CAPTION + 8, layout.dpi) - height).max(0);
        if dx == 0 && dy == 0 {
            return;
        }
        let mut rect = RECT::default();
        let mut monitor = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        unsafe {
            let screen = MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST);
            if IsZoomed(self.hwnd) != 0 || GetMonitorInfoW(screen, &mut monitor) == 0 || GetWindowRect(self.hwnd, &mut rect) == 0 {
                return;
            }
            let area = monitor.rcWork;
            let width = (rect.right - rect.left + dx).min(area.right - area.left);
            let height = (rect.bottom - rect.top + dy).min(area.bottom - area.top);
            let x = (rect.left - dx / 2).clamp(area.left, area.right - width);
            let y = (rect.top - dy / 2).clamp(area.top, area.bottom - height);
            SetWindowPos(self.hwnd, null_mut(), x, y, width, height, SWP_NOACTIVATE | SWP_NOZORDER);
        }
    }

    fn scroll_to(&self, offset: i32, focus: Option<usize>) -> Result<()> {
        {
            let mut v = self.view.borrow_mut();
            let offset = offset.clamp(0, v.layout.limit(v.catalog.cards.len()));
            if v.page != Page::Library || v.report || v.pickup.is_some() || v.offset == offset {
                return Ok(());
            }
            v.offset = offset;
        }
        self.show_cards(focus)
    }

    fn scroll(&self, notification: WPARAM) -> Result<()> {
        let v = self.view.borrow();
        let line = if v.layout.single { 1 } else { Layout::LINE };
        let distance = v.layout.extent();
        let limit = v.layout.limit(v.catalog.cards.len());
        let offset = match (notification & 0xffff) as i32 {
            SB_LINEUP => v.offset - line,
            SB_LINEDOWN => v.offset + line,
            SB_PAGEUP => v.offset - distance,
            SB_PAGEDOWN => v.offset + distance,
            SB_TOP => 0,
            SB_BOTTOM => limit,
            // Use the position carried by this event whenever it fits in the high word.
            SB_THUMBTRACK | SB_THUMBPOSITION if limit <= u16::MAX as i32 => (notification >> 16) as u16 as i32,
            SB_THUMBTRACK | SB_THUMBPOSITION => {
                let mut info = SCROLLINFO { cbSize: size_of::<SCROLLINFO>() as u32, fMask: SIF_TRACKPOS, ..Default::default() };
                // The position in WM_VSCROLL is truncated to 16 bits for long collections.
                if unsafe { GetScrollInfo(self.child(GRID), SB_VERT, &mut info) } == 0 {
                    return Ok(());
                }
                info.nTrackPos
            }
            _ => return Ok(()),
        };
        drop(v);
        self.scroll_to(offset, self.card_index(unsafe { GetFocus() }))
    }

    fn scroll_wheel(&self, delta: i16) -> Result<()> {
        let mut lines = 3u32;
        unsafe { SystemParametersInfoW(SPI_GETWHEELSCROLLLINES, 0, (&raw mut lines).cast(), 0) };
        let v = self.view.borrow();
        let distance = lines.saturating_mul(Layout::LINE as u32).min(v.layout.extent() as u32);
        let movement = self.wheel.get() + i32::from(delta) * distance as i32;
        let offset = v.offset - movement / WHEEL_DELTA as i32;
        self.wheel.set(movement % WHEEL_DELTA as i32);
        drop(v);
        self.scroll_to(offset, self.card_index(unsafe { GetFocus() }))
    }

    fn focus_card(&self, index: usize) -> Result<()> {
        let v = self.view.borrow();
        if index >= v.catalog.cards.len() || !v.settings.room {
            return Ok(());
        }
        let offset = v.layout.reveal(v.offset, index);
        drop(v);
        self.scroll_to(offset, None)?;
        let slot = index - self.view.borrow().range().start;
        unsafe { SetFocus(self.child(CARD + slot)) };
        Ok(())
    }

    fn action(&self, id: usize, library: &Library) -> Result<Option<Command>> {
        match id {
            0 => return Ok(Some(Command::CloseBrowser)),
            SETTINGS | STATUS => self.switch(Page::Settings)?,
            LIBRARY => {
                if self.view.borrow().page == Page::Settings {
                    self.switch(Page::Library)?;
                } else if self.view.borrow().scope.is_some() {
                    self.select(library, None)?;
                }
            }
            EXIT => return Ok(Some(Command::Quit)),
            ADD => return Ok(Some(Command::AddFolder)),
            SOURCES => {
                let selection = unsafe { SendMessageW(self.child(SOURCES), LB_GETCURSEL, 0, 0) };
                if selection >= 0 {
                    self.select(library, Some(selection as usize))?;
                }
            }
            AUTO_MOVE..=EXPLORER if self.view.borrow().page == Page::Settings => return Ok(self.setting_command(id)),
            _ if self.view.borrow().page != Page::Library => return Ok(None),
            OPEN => return Ok(self.view.borrow().settings.room.then_some(Command::Open)),
            SEARCH => {
                let mut text = [0; 257];
                let len = unsafe { GetWindowTextW(self.child(SEARCH), text.as_mut_ptr(), text.len() as i32) };
                let query = String::from_utf16_lossy(&text[..len as usize]);
                if self.view.borrow().query != query {
                    {
                        let mut v = self.view.borrow_mut();
                        v.query = query;
                        v.offset = 0;
                    }
                    self.reload(library)?;
                }
            }
            CLEAR => unsafe {
                SetWindowTextW(self.child(SEARCH), w!(""));
                SetFocus(self.child(SEARCH));
            },
            REFRESH | FORGET => {
                let v = self.view.borrow();
                if let Some(group) = v.scope.filter(|_| v.local()) {
                    return Ok(Some(if id == REFRESH { Command::Refresh(group) } else { Command::ForgetFolder(group) }));
                }
            }
            SURPRISE => {
                let v = self.view.borrow();
                if !v.query.is_empty() {
                    if v.catalog.cards.is_empty() || !v.settings.room {
                        return Ok(None);
                    }
                    let card = &v.catalog.cards[fastrand::usize(..v.catalog.cards.len())];
                    return Ok(Some(Command::Invite(card.pick)));
                }
                let pick = v.scope.map_or(Pick::Surprise, Pick::SurpriseFrom);
                return Ok(v.settings.room.then_some(Command::Invite(pick)));
            }
            MODE => self.toggle_view(None)?,
            ISSUES => {
                let show = !self.view.borrow().report;
                self.view.borrow_mut().report = show;
                self.arrange()?;
            }
            CARD.. => return Ok(self.view.borrow().invite(id - CARD)),
            _ => {}
        }
        Ok(None)
    }

    fn shortcut(&self, key: u16, id: usize) -> Option<Shortcut> {
        use Shortcut::{Activate, Card, Focus, Scroll};
        let v = self.view.borrow();
        Some(match key {
            VK_RETURN if id >= ADD && id != REPORT && id != LIMIT => Activate(id),
            VK_ESCAPE if v.page == Page::Settings => Activate(0),
            VK_LEFT | VK_RIGHT if (GRAVITY..=LAST_EDGE).contains(&id) => {
                let first = if id < EDGES { GRAVITY } else { EDGES };
                Focus(first + (id - first + if key == VK_LEFT { 2 } else { 1 }) % 3)
            }
            _ if v.page == Page::Settings => return None,
            VK_ESCAPE if v.report => Activate(ISSUES),
            VK_ESCAPE if v.layout.single => Activate(MODE),
            VK_ESCAPE if !v.query.is_empty() => Activate(CLEAR),
            VK_ESCAPE => Activate(0),
            VK_F if !v.report && unsafe { GetKeyState(VK_CONTROL.into()) } < 0 => Focus(SEARCH),
            VK_F5 if v.local() => Activate(REFRESH),
            VK_RETURN if id == SEARCH => Activate(CARD + v.focus_range().start - v.range().start),
            VK_NEXT | VK_PRIOR if id != SOURCES && !v.report => Scroll(if key == VK_NEXT { SB_PAGEDOWN } else { SB_PAGEUP }),
            VK_DOWN if id == SEARCH && !v.tiles.is_empty() => Card(v.focus_range().start),
            VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_HOME | VK_END if id >= CARD => {
                let index = v.range().nth(id - CARD)?;
                let stride = v.layout.columns;
                let last = v.catalog.cards.len() - 1;
                match key {
                    VK_HOME => Card(0),
                    VK_END => Card(last),
                    VK_LEFT => Card(index.saturating_sub(1)),
                    VK_RIGHT => Card((index + 1).min(last)),
                    VK_UP if index < stride => Focus(SEARCH),
                    VK_UP => Card(index - stride),
                    VK_DOWN => Card((index + stride).min(last)),
                    _ => return None,
                }
            }
            _ => return None,
        })
    }

    pub(super) fn handle(&self, msg: &MSG, library: &Library) -> Result<Option<Command>> {
        let id = unsafe { GetDlgCtrlID(msg.hwnd) } as usize;
        match msg.message {
            WM_LBUTTONDOWN | WM_RBUTTONDOWN => self.focus_cues(UIS_SET),
            WM_KEYDOWN if matches!(msg.wParam as u16, VK_TAB | VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_HOME | VK_END) => {
                self.focus_cues(UIS_CLEAR)
            }
            _ => {}
        }
        if self.view.borrow().pickup.is_some() {
            match msg.message {
                WM_LBUTTONUP | WM_MOUSEMOVE => {
                    let result = self.move_pickup(msg);
                    if msg.message == WM_LBUTTONUP || result.is_err() {
                        self.cancel_pickup();
                    }
                    return result;
                }
                WM_KEYDOWN if msg.wParam == VK_ESCAPE as usize => {
                    self.cancel_pickup();
                    return Ok(None);
                }
                WM_KEYDOWN | WM_MOUSEWHEEL | WM_RBUTTONUP | WM_LBUTTONDOWN => return Ok(None),
                _ => {}
            }
        }
        match msg.message {
            ACTION => return self.action(msg.wParam, library),
            WM_LBUTTONDOWN if id >= CARD && self.begin_pickup(msg, id - CARD)? => return Ok(None),
            WM_RBUTTONUP | WM_CONTEXTMENU if id >= CARD && self.view.borrow().page == Page::Library => {
                self.toggle_view(Some(id - CARD))?;
                return Ok(None);
            }
            WM_MOUSEWHEEL if id != REPORT && self.view.borrow().page == Page::Library => {
                // With focus-based wheel routing the sidebar can still own the
                // keyboard while the pointer is already over the results.
                let point = POINT { x: msg.lParam as i16 as i32, y: (msg.lParam >> 16) as i16 as i32 };
                let mut bounds = RECT::default();
                unsafe { GetWindowRect(self.child(GRID), &mut bounds) };
                if id != SOURCES || unsafe { PtInRect(&bounds, point) } != 0 {
                    self.scroll_wheel((msg.wParam >> 16) as i16)?;
                    return Ok(None);
                }
            }
            WM_MOUSEMOVE | WM_MOUSELEAVE if id >= ADD => {
                let old = self.view.borrow().hover;
                let hover = if msg.message == WM_MOUSELEAVE { 0 } else { id };
                if hover != old {
                    self.view.borrow_mut().hover = hover;
                    unsafe {
                        if old != 0 {
                            InvalidateRect(self.child(if old >= CARD { GRID } else { old }), null(), 0);
                        }
                        if hover != 0 {
                            TrackMouseEvent(&mut TRACKMOUSEEVENT {
                                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                                dwFlags: TME_LEAVE,
                                hwndTrack: msg.hwnd,
                                dwHoverTime: 0,
                            });
                            InvalidateRect(if id >= CARD { self.child(GRID) } else { msg.hwnd }, null(), 0);
                        }
                    }
                }
            }
            WM_KEYDOWN if msg.wParam == VK_TAB as usize => {
                let reverse = unsafe { GetKeyState(VK_SHIFT.into()) } < 0;
                let next = unsafe { GetNextDlgTabItem(self.hwnd, msg.hwnd, reverse as i32) };
                if let Some(index) = self.card_index(next) {
                    self.focus_card(index)?;
                } else {
                    unsafe { SetFocus(next) };
                }
                return Ok(None);
            }
            WM_KEYDOWN => match self.shortcut(msg.wParam as u16, id) {
                Some(Shortcut::Focus(next)) => unsafe {
                    SetFocus(self.child(next));
                    if next == SEARCH {
                        SendMessageW(self.child(SEARCH), EM_SETSEL, 0, -1);
                    }
                    return Ok(None);
                },
                Some(Shortcut::Card(index)) => {
                    self.focus_card(index)?;
                    return Ok(None);
                }
                Some(Shortcut::Scroll(command)) => {
                    self.scroll(command as WPARAM)?;
                    return Ok(None);
                }
                Some(Shortcut::Activate(action)) => {
                    if msg.lParam & (1 << 30) != 0 {
                        return Ok(None);
                    }
                    return self.action(action, library);
                }
                None => {}
            },
            _ => {}
        }
        unsafe {
            TranslateMessage(msg);
            DispatchMessageW(msg);
        }
        Ok(None)
    }

    pub(super) fn update(&self, library: &Library, settings: Settings, now: Duration) -> Result<Option<Duration>> {
        if let Some(error) = self.error.take() {
            return Err(error);
        }
        if unsafe { IsIconic(self.hwnd) } != 0 {
            return Ok(None);
        }
        let previous = self.view.borrow().settings;
        if previous != settings {
            self.view.borrow_mut().settings = settings;
            if previous.limit != settings.limit {
                self.set_limit(settings.limit);
            }
            self.sync_settings();
            // A change in the online count should never reposition the grid.
            if previous.room != settings.room {
                self.cancel_pickup();
                self.arrange()?;
            }
        }
        let pending = self.view.borrow().catalog.scanning;
        if pending > 0
            && self.view.borrow().pickup.is_none()
            && library.collections().iter().filter(|group| group.index().is_none()).count() != pending
        {
            self.reload(library)?;
        }
        Ok((self.view.borrow().catalog.scanning > 0).then(|| now + Duration::from_millis(120)))
    }

    // A window timer can present newly decoded art even inside the native
    // move/size and scrollbar loops. Still artwork needs no timer.
    fn animate(&self) -> Result<()> {
        unsafe { KillTimer(self.hwnd, PREVIEWS) };
        if unsafe { IsIconic(self.hwnd) } != 0 || self.view.borrow().page == Page::Settings {
            return Ok(());
        }
        let now = self.opened.elapsed();
        let mut v = self.view.borrow_mut();
        let mut delay = None;
        let mut fit = None;
        let layout = v.layout;
        let grid = self.child(GRID);
        let mut rect = RECT::default();
        unsafe { GetClientRect(grid, &mut rect) };
        let width = v.card_width(rect.right);
        let View { pickup, tiles, offset, .. } = &mut *v;
        for (&index, tile) in tiles {
            let mut changed = false;
            let remaining = match tile.result.get() {
                None => Some(Duration::from_millis(40)),
                Some(None) => {
                    if tile.image.is_none() {
                        changed = true;
                    }
                    None
                }
                Some(Some(clip)) => {
                    let sample = clip.sample(now);
                    if layout.single && tile.image.is_none() {
                        fit = Some(sample.image.dimensions());
                    }
                    if !tile.image.as_ref().is_some_and(|image| Arc::ptr_eq(image, &sample.image)) {
                        if let Some(pickup) = pickup {
                            pickup.animate(index, &sample.image)?;
                        }
                        tile.image = Some(sample.image);
                        changed = true;
                    }
                    sample.remaining
                }
            };
            if changed {
                let dirty = layout.card(width, index, *offset);
                unsafe { InvalidateRect(grid, &dirty, 0) };
            }
            delay = delay.into_iter().chain(remaining).min();
        }
        drop(v);
        if let Some(remaining) = delay {
            let ms = remaining.as_nanos().div_ceil(1_000_000).clamp(16, i32::MAX as u128);
            unsafe { SetTimer(self.hwnd, PREVIEWS, ms as u32, None) };
        }
        if let Some(size) = fit {
            self.fit(layout, size);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::Card;

    #[test]
    fn switching_pages_preserves_the_collection_search_view_and_scroll_position() {
        let library = Library::default();
        let browser = Browser::new(&library, Settings::default(), |_, _| Ok(())).unwrap();
        let activate = |id| browser.action(id, &library).unwrap();
        let shown = |id| unsafe { GetWindowLongW(browser.child(id), GWL_STYLE) as u32 & WS_VISIBLE != 0 };
        unsafe {
            SendMessageW(browser.child(SOURCES), LB_SETCURSEL, 0, 0);
        }
        activate(SOURCES);
        unsafe { SetWindowTextW(browser.child(SEARCH), w!("i")) };
        activate(SEARCH);
        activate(MODE);
        browser.scroll(SB_BOTTOM as usize).unwrap();
        let index = browser.view.borrow().offset;
        assert!(index > 0);
        let invite = activate(CARD);
        assert!(matches!(invite, Some(Command::Invite(_))));
        activate(SETTINGS);
        assert!(shown(NETWORK) && !shown(SEARCH) && !shown(GRID));
        assert_eq!(activate(CARD), None);
        assert_eq!(activate(OPEN), None);
        browser.scroll(SB_TOP as usize).unwrap();
        activate(LIBRARY);
        assert!(shown(SEARCH) && shown(GRID) && !shown(NETWORK));
        {
            let view = browser.view.borrow();
            assert_eq!(view.scope, Some(0));
            assert_eq!(view.query, "i");
            assert!(view.layout.single);
            assert_eq!(view.offset, index);
        }
        assert_eq!(activate(CARD), invite);
        activate(LIBRARY);
        assert!(browser.view.borrow().scope.is_none());
        assert!(browser.view.borrow().query.is_empty());
        assert_eq!(activate(EXIT), Some(Command::Quit));
        assert_eq!(activate(0), Some(Command::CloseBrowser));
    }

    #[test]
    fn scrolling_exposes_partial_rows_and_reaches_every_card() {
        for (width, height) in [(638, 374), (822, 525), (1084, 661), (1890, 1080)] {
            for count in [0, 1, 3, 17, 117] {
                for single in [false, true] {
                    let layout = Layout::new(width, height, 96, single, count);
                    let limit = layout.limit(count);
                    assert_eq!(layout.visible(0, count).start, 0);
                    assert_eq!(layout.visible(limit, count).end, count);
                    for index in 0..count {
                        for from in [0, limit] {
                            let offset = layout.reveal(from, index);
                            assert!((0..=limit).contains(&offset));
                            assert!(layout.visible(offset, count).contains(&index));
                            let card = layout.card(500, index, offset);
                            assert!(card.top >= 0 && card.bottom <= layout.bounds(GRID, 1)[3]);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_native_move_keeps_ticking_even_after_the_ledge_stops_moving() {
        let ticks = Rc::new(RefCell::new(Vec::new()));
        let record = Rc::clone(&ticks);
        let browser = Browser::new(&Library::default(), Settings::default(), move |hwnd, moved| {
            record.borrow_mut().push((hwnd, moved));
            Ok(())
        })
        .unwrap();
        let hwnd = browser.hwnd;
        unsafe {
            SendMessageW(hwnd, WM_ENTERSIZEMOVE, 0, 0);
            SendMessageW(hwnd, WM_TIMER, MOTION, 0);
            SendMessageW(hwnd, WM_TIMER, MOTION, 0);
            assert_ne!(SetWindowPos(hwnd, null_mut(), 100, 120, 0, 0, SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOSIZE), 0);
            SendMessageW(hwnd, WM_TIMER, MOTION, 0);
            SendMessageW(hwnd, WM_EXITSIZEMOVE, 0, 0);
        }
        assert_eq!(*ticks.borrow(), [(hwnd, true), (hwnd, false), (hwnd, true)]);
    }

    #[test]
    fn native_resize_and_scroll_work_without_the_outer_message_loop() {
        let browser = Browser::new(&Library::default(), Settings::default(), |_, _| Ok(())).unwrap();
        let grid = browser.child(GRID);
        let built_ins = browser.view.borrow().catalog.cards.len();
        let mut guests = (built_ins..4000).map(|entry| Card {
            name: format!("Guest {entry}"),
            source: "Guests".into(),
            pick: Pick::Named { collection: 1, entry },
            pack: Pack::PIP,
        });
        let resize = |width, height| unsafe {
            let dpi = GetDpiForWindow(browser.hwnd) as i32;
            let flags = SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOZORDER;
            assert_ne!(SetWindowPos(browser.hwnd, null_mut(), 0, 0, px(width, dpi), px(height, dpi), flags), 0);
            browser.view.borrow().range()
        };
        let home = resize(730, 540);
        browser.view.borrow_mut().catalog.cards.extend(guests.by_ref().take(32));
        let narrow = resize(690, 430);
        for (code, position) in [(SB_THUMBTRACK, 235), (SB_THUMBTRACK, 15), (SB_THUMBPOSITION, 0)] {
            unsafe { SendMessageW(grid, WM_VSCROLL, code as usize | (position << 16), 0) };
            assert_eq!(browser.view.borrow().offset, position as i32);
        }
        let first = browser.view.borrow().tiles[&0].result.clone();
        // Supply enough entries to exceed the 16-bit position in WM_VSCROLL.
        browser.view.borrow_mut().catalog.cards.extend(guests);
        let wide = resize(1120, 720);
        assert!(wide.len() > narrow.len());
        assert!(Arc::ptr_eq(&first, &browser.view.borrow().tiles[&0].result));
        let info = SCROLLINFO { cbSize: size_of::<SCROLLINFO>() as u32, fMask: SIF_POS, nPos: 70_000, ..Default::default() };
        unsafe {
            assert_eq!(SetScrollInfo(grid, SB_VERT, &info, 0), info.nPos);
            let message = SB_THUMBTRACK as usize | ((info.nPos as u16 as usize) << 16);
            SendMessageW(grid, WM_VSCROLL, message, 0);
        }
        let anchor = {
            let v = browser.view.borrow();
            assert_eq!(v.offset, info.nPos);
            assert_eq!(v.tiles.len(), v.range().len());
            let index = v.range().start;
            assert!(matches!(v.invite(0), Some(Command::Invite(Pick::Named { collection: 1, entry })) if entry == index));
            index
        };
        assert!(!browser.view.borrow().tiles.contains_key(&0));
        assert!(resize(730, 540).contains(&anchor));
        unsafe { SendMessageW(grid, WM_VSCROLL, SB_BOTTOM as usize, 0) };
        assert_eq!(browser.view.borrow().range().end, 4000);
        browser.select(&Library::default(), Some(0)).unwrap();
        assert_eq!(browser.view.borrow().offset, 0);
        assert_eq!(browser.view.borrow().catalog.cards.len(), built_ins);
        assert_eq!(browser.view.borrow().range(), home);
    }
}
