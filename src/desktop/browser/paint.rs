//! Double-buffer the browser chrome and each native owner-drawn control.
//! Only the chrome uses logical coordinates. Artwork is composited pixel for pixel.

use super::*;
use windows_sys::Win32::UI::Controls::{ODS_DISABLED, ODS_FOCUS, ODS_NOFOCUSRECT, ODS_SELECTED, TBM_GETTHUMBRECT};

const SIDE: u32 = 0x25243f;
const PAPER: u32 = 0xf6f6fb;
const INK: u32 = 0x24223d;
const MUTED: u32 = 0x676782;
const PURPLE: u32 = 0x6546cd;
const PALE: u32 = 0xece8ff;
const WHITE: u32 = 0xffffff;

fn bgr(rgb: u32) -> u32 {
    rgb.swap_bytes() >> 8
}

pub(super) fn sidebar_brush(dc: HDC) -> HBRUSH {
    unsafe {
        SetDCBrushColor(dc, bgr(SIDE));
        GetStockObject(DC_BRUSH)
    }
}

pub(in crate::desktop) struct Fonts {
    pub body: HFONT,
    small: HFONT,
    pub(in crate::desktop) bold: HFONT,
    title: HFONT,
    badge: HICON,
}

impl Fonts {
    pub(in crate::desktop) fn new(dpi: i32) -> Self {
        let create = |size, weight| unsafe {
            CreateFontW(-px(size, dpi), 0, 0, 0, weight, 0, 0, 0, DEFAULT_CHARSET.into(), 0, 0, CLEARTYPE_QUALITY.into(), 0, w!("Segoe UI"))
        };
        Self { body: create(15, 400), small: create(13, 400), bold: create(15, 600), title: create(24, 700), badge: tray::fox(24) }
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        unsafe {
            for font in [self.body, self.small, self.bold, self.title] {
                DeleteObject(font);
            }
            DestroyIcon(self.badge);
        }
    }
}

fn logical(size: i32, dpi: i32) -> i32 {
    (size * 96 + dpi / 2) / dpi
}

struct Canvas {
    dc: HDC,
    pixels: *mut u32,
    stride: i32,
    height: i32,
    dpi: i32,
}

impl Canvas {
    fn draw(dest: HDC, rect: RECT, dpi: i32, draw: impl FnOnce(&Self, i32, i32)) {
        let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
        if width <= 0 || height <= 0 {
            return;
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            let dc = CreateCompatibleDC(dest);
            if dc.is_null() {
                return;
            }
            let mut bits = null_mut();
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if !bitmap.is_null() {
                SelectObject(dc, bitmap);
                SelectObject(dc, GetStockObject(NULL_PEN));
                SelectObject(dc, GetStockObject(DC_BRUSH));
                SetBkMode(dc, TRANSPARENT as i32);
                let canvas = Self { dc, pixels: bits.cast(), stride: width, height, dpi };
                draw(&canvas, logical(width, dpi), logical(height, dpi));
                BitBlt(dest, rect.left, rect.top, width, height, dc, 0, 0, SRCCOPY);
            }
            DeleteDC(dc);
            DeleteObject(bitmap);
        }
    }

    fn rect(&self, [x, y, w, h]: [i32; 4]) -> RECT {
        RECT { left: px(x, self.dpi), top: px(y, self.dpi), right: px(x + w, self.dpi), bottom: px(y + h, self.dpi) }
    }

    fn fill(&self, bounds: [i32; 4], color: u32) {
        unsafe {
            SetDCBrushColor(self.dc, bgr(color));
            FillRect(self.dc, &self.rect(bounds), GetStockObject(DC_BRUSH));
        }
    }

    fn round(&self, bounds: [i32; 4], radius: i32, color: u32) {
        let r = self.rect(bounds);
        let d = px(2 * radius, self.dpi);
        unsafe {
            SetDCBrushColor(self.dc, bgr(color));
            RoundRect(self.dc, r.left, r.top, r.right + 1, r.bottom + 1, d, d);
        }
    }

    fn text(&self, bounds: [i32; 4], text: &str, font: HFONT, color: u32, align: u32) {
        let words = wide(text);
        let flags = DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX | align;
        unsafe {
            SelectObject(self.dc, font);
            SetTextColor(self.dc, bgr(color));
            DrawTextW(self.dc, words.as_ptr(), -1, &mut self.rect(bounds), flags);
        }
    }

    fn star(&self, x: i32, y: i32, color: u32) {
        self.fill([x - 2, y, 6, 2], color);
        self.fill([x, y - 2, 2, 6], color);
    }

    fn focus(&self, item: &DRAWITEMSTRUCT, w: i32, h: i32, color: u32) {
        if item.itemState & (ODS_FOCUS | ODS_NOFOCUSRECT) == ODS_FOCUS {
            let mark = match item.CtlID as usize {
                AUTO_MOVE | ON_TOP | SHADOWS | NETWORK => [1, h / 2 - 5, 3, 10],
                _ => [w / 2 - 8, h - 5, 16, 2],
            };
            self.round(mark, 1, color);
        }
    }

    fn sprite(&self, image: &RgbaImage, area: RECT) {
        // Finish queued drawing before accessing the top-down DIB. Large
        // sprites are clipped to the stage, never resampled to fit a tile.
        unsafe { GdiFlush() };
        let count = self.stride as usize * self.height as usize;
        let pixels = unsafe { std::slice::from_raw_parts_mut(self.pixels, count) };
        composite(pixels, self.stride, area, image);
    }

    fn skyline(&self, h: i32) {
        for i in 0..20 {
            let x = i * 11;
            let y = h - 24 - ((i * i * 7 + i * 5) % 29);
            self.fill([x, y, 12, h - y], 0x45406b);
            for j in 0..3 {
                if (i + j) % 3 == 0 {
                    self.fill([x + 3, y + 5 + j * 7, 3, 3], 0xdd98b8);
                }
            }
        }
        for i in 0..14 {
            let x = i * 15;
            let y = h - 8 - ((i * 19) % 25);
            self.fill([x, y, 16, h - y], 0x15172f);
            self.fill([x + 4, y + 4, 3, 3], 0x9f8bdf);
        }
        self.round([143, h - 75, 20, 20], 10, 0xffdf92);
        self.round([150, h - 78, 18, 18], 9, SIDE);
        self.star(34, h - 64, 0xffcda8);
        self.star(102, h - 79, 0xb7a9ff);
        self.star(182, h - 58, 0xc2b6ff);
    }
}

// Rendering and pickup share the same physical pixels, including clipped artwork.
pub(super) fn stage(width: i32, height: i32, dpi: i32) -> RECT {
    RECT { left: px(3, dpi), top: px(3, dpi), right: px(logical(width, dpi) - 3, dpi), bottom: px(logical(height, dpi) - CAPTION - 1, dpi) }
}

pub(super) fn origin(area: RECT, image: &RgbaImage) -> POINT {
    POINT {
        x: area.left + (area.right - area.left - image.width() as i32).div_euclid(2),
        y: area.top + (area.bottom - area.top - image.height() as i32).div_euclid(2),
    }
}

fn composite(pixels: &mut [u32], stride: i32, area: RECT, image: &RgbaImage) {
    let POINT { x, y } = origin(area, image);
    let height = (pixels.len() / stride as usize) as i32;
    for row in area.top.max(y).max(0)..area.bottom.min(y + image.height() as i32).min(height) {
        for col in area.left.max(x).max(0)..area.right.min(x + image.width() as i32).min(stride) {
            let [red, green, blue, alpha] = image.get_pixel((col - x) as u32, (row - y) as u32).0;
            if alpha == 0 {
                continue;
            }
            let pixel = &mut pixels[(row * stride + col) as usize];
            let [_, r, g, b] = pixel.to_be_bytes();
            let over = |src: u8, dst: u8| src.saturating_add((u16::from(dst) * u16::from(255 - alpha) / 255) as u8);
            *pixel = u32::from_be_bytes([0, over(red, r), over(green, g), over(blue, b)]);
        }
    }
}

pub(in crate::desktop) fn info_header(item: &DRAWITEMSTRUCT, f: &Fonts, name: &str, collection: &str, image: &RgbaImage) {
    let dpi = unsafe { GetDpiForWindow(item.hwndItem) } as i32;
    Canvas::draw(item.hDC, item.rcItem, dpi, |c, w, h| {
        c.fill([0, 0, w + 1, h + 1], SIDE);
        // Borrow a little of the header padding for larger poses. The artwork
        // itself stays at its authored pixel size, just as in the library.
        let extent = logical(image.width().max(image.height()) as i32, dpi);
        let side = (extent + 8).clamp(h - 24, h - 12);
        let top = (h - side) / 2;
        c.round([16, top, side, side], 10, 0x3d3964);
        c.star(26, top + 11, 0xffda96);
        c.star(side + 5, h - top - 12, 0xaba4ed);
        c.sprite(image, c.rect([18, top + 2, side - 4, side - 4]));
        let x = side + 34;
        c.text([x, h / 2 - 30, w - x - 150, 32], name, f.title, WHITE, 0);
        c.text([x, h / 2 + 4, w - x - 18, 22], collection, f.body, 0xccc8ef, 0);
        let dimensions = format!("{} × {} px", image.width(), image.height());
        c.text([w - 146, h / 2 - 29, 122, 32], &dimensions, f.small, 0xccc8ef, DT_RIGHT);
    });
}

pub(in crate::desktop) fn info_button(item: &DRAWITEMSTRUCT, f: &Fonts) {
    let dpi = unsafe { GetDpiForWindow(item.hwndItem) } as i32;
    let mut label = [0; 64];
    let length = unsafe { GetWindowTextW(item.hwndItem, label.as_mut_ptr(), label.len() as i32) };
    let text = String::from_utf16_lossy(&label[..length as usize]).replace('&', "");
    Canvas::draw(item.hDC, item.rcItem, dpi, |c, w, h| {
        let pressed = item.itemState & ODS_SELECTED != 0;
        let (bg, fg) = if item.CtlID == IDOK as u32 {
            (if pressed { 0x5236b1 } else { PURPLE }, WHITE)
        } else {
            (if pressed { 0xddd7ff } else { PALE }, PURPLE)
        };
        c.fill([0, 0, w + 1, h + 1], WHITE);
        c.round([0, 0, w, h], 8, bg);
        c.text([0, 0, w, h], &text, f.bold, fg, DT_CENTER);
        c.focus(item, w, h, fg);
    });
}

pub(super) fn background(v: &View, dc: HDC, limit: usize) {
    let l = v.layout;
    let (x, right) = (Layout::X, l.width - 24);
    let rect = RECT { left: 0, top: 0, right: px(l.width + 1, l.dpi), bottom: px(l.height + 1, l.dpi) };
    Canvas::draw(dc, rect, l.dpi, |c, _, _| {
        let f = &v.fonts;
        let h = l.height;
        c.fill([0, 0, Layout::SIDE, h + 1], SIDE);
        let groups = v.catalog.groups.len();
        let [_, add, _, height] = l.logical(ADD, groups);
        if add + height + 85 < h - 90 {
            c.skyline(h - 90);
        }
        c.fill([16, h - 46, Layout::SIDE - 32, 1], 0x464665);
        c.fill([Layout::SIDE, 0, l.width - Layout::SIDE + 1, h + 1], PAPER);
        unsafe {
            DrawIconEx(c.dc, px(23, l.dpi), px(36, l.dpi) - 12, f.badge, 24, 24, 0, null_mut(), DI_NORMAL);
        }
        c.text([57, 13, 134, 43], "Sprites", f.title, WHITE, 0);
        c.text([24, l.source_top() - 30, 164, 24], "COLLECTIONS", f.small, 0xb3add6, 0);
        if v.page == Page::Settings {
            settings_background(c, v, limit);
            return;
        }
        let title = v.group().map_or("Library", |g| &g.label);
        let open = l.logical(OPEN, groups)[0];
        c.text([x, 15, open - x - 6, 42], title, f.title, INK, 0);
        let width = right - x - if v.catalog.issues.is_empty() { 0 } else { 108 };
        if v.report {
            c.text([x, 70, width, 40], "Skipped sprites", f.bold, INK, 0);
            c.round([x, Layout::Y, right - x, h - Layout::Y - 74], 10, WHITE);
        } else {
            c.round([x, 70, width, 40], 9, 0xdad8e7);
            c.round([x + 1, 71, width - 2, 38], 8, WHITE);
            c.round([x + 13, 82, 13, 13], 7, MUTED);
            c.round([x + 15, 84, 9, 9], 5, WHITE);
            for i in 0..5 {
                c.fill([x + 23 + i, 92 + i, 2, 2], MUTED);
            }
            c.text([x + 36, 70, 56, 40], "Search", f.body, MUTED, 0);
            c.fill([x + 92, 80, 1, 20], 0xdad8e7);
        }
        if v.catalog.cards.is_empty() && !v.report {
            let empty = if v.group().is_some_and(|g| g.missing) {
                "Folder unavailable. Reconnect it and refresh."
            } else if v.group().is_some_and(|g| g.count.is_none()) {
                "Reading folder…"
            } else if !v.query.is_empty() {
                "No matching sprites"
            } else {
                "No playable sprites in this folder"
            };
            c.text([x, (h + 30) / 2, right - x, 36], empty, f.bold, MUTED, DT_CENTER);
        }
        c.fill([x, h - 55, right - x, 1], 0xe2dfec);
        let dragging = v.lifted().is_some();
        if !v.local() {
            let hint = if dragging {
                "Release outside the library"
            } else if !v.settings.room {
                "Check Sprite limit in Settings"
            } else if v.catalog.scanning > 0 {
                "Reading folders…"
            } else if v.report {
                "Sprites that need attention"
            } else if v.catalog.cards.is_empty() {
                "Try a different name"
            } else {
                "Click to invite or drag to desktop"
            };
            c.text([x, h - 47, 204, 38], hint, f.small, MUTED, 0);
        }
        let total = v.catalog.cards.len();
        let text = if dragging {
            "Esc to cancel".into()
        } else if !v.settings.room {
            "Sprite limit reached".to_owned()
        } else if v.report {
            format!("{} skipped", v.catalog.issues.len())
        } else if total == 1 {
            "1 sprite".into()
        } else {
            format!("{total} sprites")
        };
        c.text([right - 154, h - 47, 154, 38], &text, f.small, MUTED, DT_RIGHT);
    });
}

fn settings_background(c: &Canvas, v: &View, limit: usize) {
    let l = v.layout;
    let f = &v.fonts;
    let x = Layout::X;
    let width = l.width - x - 24;
    let pad = if l.compact() { 12 } else { 18 };
    let top = if l.height < 460 { 9 } else { 15 };
    c.text([x, top, 140, 42], "Settings", f.title, INK, 0);
    c.text([x + 145, top, width - 145, 42], "Changes are saved automatically", f.small, MUTED, DT_RIGHT);
    for (first, last) in [(AUTO_MOVE, EDGES), (NETWORK, EXPLORER)] {
        let [_, y, _, _] = l.settings_row(first);
        let [_, bottom, _, row] = l.settings_row(last);
        let height = bottom + row - y;
        c.round([x, y, width, height], 12, 0xdeddee);
        c.round([x + 1, y + 1, width - 2, height - 2], 11, WHITE);
    }
    for id in [ON_TOP, SHADOWS, LIMIT, GRAVITY, EDGES, EXPLORER] {
        let [_, y, _, _] = l.settings_row(id);
        c.fill([x + pad, y, width - 2 * pad, 1], 0xecebf4);
    }
    for (id, label) in [(LIMIT, "Sprite limit"), (GRAVITY, "Gravity"), (EDGES, "Screen edges")] {
        let [_, y, _, h] = l.settings_row(id);
        c.text([x + pad, y, width - 2 * pad, h], label, f.bold, INK, 0);
        if id == LIMIT {
            c.text([x + width - pad - 52, y, 52, h], &limit.to_string(), f.bold, PURPLE, DT_RIGHT);
        } else {
            let [left, top, _, height] = l.settings_bounds(id);
            let inset = if h < 36 { 1 } else { 2 };
            c.round([left - 2, top - inset, x + width - pad - left + 4, height + 2 * inset], 8, 0xf1eff9);
        }
    }
    let [_, y, _, h] = l.settings_row(EXPLORER);
    let copy = if l.compact() { "Open with, thumbnails and icons" } else { "Manage Open with, thumbnails and per-file icons." };
    c.text([x + pad, y + h / 2 - 23, width - 140, 22], "File Explorer", f.bold, INK, 0);
    c.text([x + pad, y + h / 2 + 1, width - 140, 20], copy, f.small, MUTED, 0);
}

// Use the native thumb position so the paint follows Windows hit testing and keyboard input.
pub(super) fn slider(v: &View, draw: &NMCUSTOMDRAW) {
    let hwnd = draw.hdr.hwndFrom;
    let mut thumb = RECT::default();
    let mut rect = RECT::default();
    unsafe {
        GetClientRect(hwnd, &mut rect);
        SendMessageW(hwnd, TBM_GETTHUMBRECT, 0, &mut thumb as *mut RECT as isize);
    }
    let focus = unsafe { GetFocus() == hwnd && SendMessageW(hwnd, WM_QUERYUISTATE, 0, 0) as u32 & UISF_HIDEFOCUS == 0 };
    Canvas::draw(draw.hdc, rect, v.layout.dpi, |c, w, h| {
        let x = logical((thumb.left + thumb.right) / 2, c.dpi);
        let y = h / 2;
        c.fill([0, 0, w + 1, h + 1], WHITE);
        c.round([8, y - 2, w - 16, 4], 2, 0xdedbee);
        c.round([8, y - 2, x - 8, 4], 2, PURPLE);
        let accent = if v.hover == LIMIT { 0x5236b1 } else { PURPLE };
        c.round([x - 8, y - 8, 16, 16], 8, accent);
        c.round([x - 4, y - 4, 8, 8], 4, WHITE);
        if focus {
            c.round([x - 6, y + 10, 12, 2], 1, PURPLE);
        }
    });
}

fn setting(c: &Canvas, v: &View, id: usize, hot: bool, w: i32, h: i32) {
    let f = &v.fonts;
    let middle = h / 2;
    c.fill([0, 0, w + 1, h + 1], WHITE);
    match id {
        AUTO_MOVE | ON_TOP | SHADOWS | NETWORK => {
            let (text, on) = v.settings.switch(id);
            let right = w - 7;
            let y = if id == NETWORK { middle - 23 } else { middle - 11 };
            c.text([7, y, w - 62, 22], text, f.bold, if hot { PURPLE } else { INK }, 0);
            if id == NETWORK {
                let hint = v.settings.network_hint(v.layout.compact());
                c.text([7, middle + 1, w - 62, 20], hint, f.small, MUTED, 0);
            }
            let accent = if hot {
                0x5236b1
            } else if on {
                PURPLE
            } else {
                0x8988a1
            };
            c.round([right - 41, middle - 11, 40, 22], 11, accent);
            if on {
                c.round([right - 18, middle - 6, 12, 12], 6, WHITE);
            } else {
                c.round([right - 40, middle - 10, 38, 20], 10, WHITE);
                c.round([right - 36, middle - 6, 12, 12], 6, accent);
            }
        }
        GRAVITY..=LAST_EDGE => {
            let (label, choice) = settings::CHOICES[id - GRAVITY];
            let selected = v.settings.selected(choice);
            c.fill([0, 0, w + 1, h + 1], 0xf1eff9);
            if selected {
                c.round([0, 0, w, h], 6, 0xd8d1f7);
                c.round([1, 1, w - 2, h - 2], 5, WHITE);
            } else if hot {
                c.round([0, 0, w, h], 6, 0xe6e1fb);
            }
            c.text([0, 0, w, h], label, f.small, if selected || hot { 0x5434bd } else { 0x524f70 }, DT_CENTER);
        }
        EXPLORER => {
            c.round([0, 0, w, h], 8, if hot { 0xddd7ff } else { PALE });
            c.text([0, 0, w, h], "Configure…", f.bold, PURPLE, DT_CENTER);
        }
        _ => unreachable!(),
    }
}

fn navigation(c: &Canvas, v: &View, id: usize, hot: bool, w: i32, h: i32) {
    let f = &v.fonts;
    let active = match id {
        LIBRARY => v.page == Page::Library && v.scope.is_none(),
        SETTINGS => v.page == Page::Settings,
        _ => false,
    };
    let bg = if active {
        0x4b427c
    } else if hot {
        0x3c385d
    } else {
        SIDE
    };
    c.fill([0, 0, w + 1, h + 1], SIDE);
    c.round([0, 1, w, h - 2], 7, bg);
    let accent = if active { 0xffdda1 } else { 0xc4bdee };
    let y = h / 2;
    let (label, font, color) = match id {
        LIBRARY => {
            for (x, dy) in [(12, -6), (19, -6), (12, 1), (19, 1)] {
                c.fill([x, y + dy, 5, 5], accent);
            }
            c.text([w - 43, 0, 32, h], &v.total().to_string(), f.small, 0xccc7f4, DT_RIGHT);
            ("Library", f.bold, WHITE)
        }
        SETTINGS => {
            c.fill([17, y - 8, 4, 16], accent);
            c.fill([11, y - 2, 16, 4], accent);
            for x in [13, 22] {
                for dy in [-6, 3] {
                    c.fill([x, y + dy, 3, 3], accent);
                }
            }
            c.round([13, y - 6, 12, 12], 6, accent);
            c.round([16, y - 3, 6, 6], 3, bg);
            ("Settings", f.bold, WHITE)
        }
        ADD => {
            c.fill([12, y - 1, 14, 2], accent);
            c.fill([18, y - 7, 2, 14], accent);
            ("Add folder…", f.body, 0xdfdcf4)
        }
        STATUS => {
            let dot = match v.settings.connection {
                Connection::Offline => 0xaaa6c9,
                Connection::Connecting => 0xffdd99,
                Connection::Online(_) => 0x6ce6cb,
            };
            c.round([13, y - 4, 8, 8], 4, dot);
            c.text([31, 0, w - 32, h], &tray::status(v.settings.connection), f.small, 0xd7d4ef, 0);
            return;
        }
        EXIT => {
            c.round([12, y - 6, 14, 14], 7, accent);
            c.round([14, y - 4, 10, 10], 5, bg);
            c.fill([16, y - 7, 6, 5], bg);
            c.fill([18, y - 8, 2, 8], accent);
            ("Exit Sprites", f.bold, WHITE)
        }
        _ => unreachable!(),
    };
    c.text([38, 0, w - 48, h], label, font, color, 0);
}

fn source(c: &Canvas, v: &View, index: usize, selected: bool, w: i32, h: i32) {
    let f = &v.fonts;
    let Some(group) = v.catalog.groups.get(index) else { return };
    let count = if group.missing { "!".into() } else { group.count.map_or_else(|| "…".into(), |n| n.to_string()) };
    if selected {
        c.round([0, 1, w, h - 2], 7, 0x4b427c);
    }
    let color = if selected { WHITE } else { 0xdfdcf4 };
    let accent = if selected { 0xffdda1 } else { 0xbcb3eb };
    let y = h / 2 - 6;
    c.fill([11, y, 6, 3], accent);
    c.fill([11, y + 2, 14, 10], accent);
    c.fill([12, y + 4, 12, 1], SIDE);
    c.text([38, 0, w - 79, h], &group.label, if selected { f.bold } else { f.body }, color, 0);
    c.text([w - 43, 0, 32, h], &count, f.small, 0xccc7f4, DT_RIGHT);
}

pub(super) fn grid(v: &View, dc: HDC, rect: RECT) {
    let width = v.card_width(rect.right);
    let focus = unsafe { GetFocus() };
    let keyboard = !focus.is_null() && unsafe { SendMessageW(focus, WM_QUERYUISTATE, 0, 0) } as u32 & UISF_HIDEFOCUS == 0;
    let focused = keyboard.then(|| unsafe { GetDlgCtrlID(focus) } as usize);
    Canvas::draw(dc, rect, v.layout.dpi, |c, w, h| {
        c.fill([0, 0, w + 1, h + 1], PAPER);
        for (slot, index) in v.range().enumerate() {
            let area = v.layout.card(width, index, v.offset);
            if unsafe { RectVisible(dc, &area) } == 0 {
                continue;
            }
            let id = CARD + slot;
            let hot = v.settings.room && id == v.hover;
            // Draw in card coordinates directly into the shared grid bitmap.
            unsafe {
                let saved = SaveDC(c.dc);
                if saved != 0 {
                    IntersectClipRect(c.dc, area.left, area.top, area.right, area.bottom);
                    SetViewportOrgEx(c.dc, area.left, area.top, null_mut());
                    tile(c, v, index, hot, focused == Some(id), area);
                    RestoreDC(c.dc, saved);
                }
            }
        }
    });
}

fn tile(c: &Canvas, v: &View, index: usize, hot: bool, focused: bool, area: RECT) {
    let Some(data) = v.tiles.get(&index) else { return };
    let Some(card) = v.catalog.cards.get(index) else { return };
    let (width, height) = (area.right - area.left, area.bottom - area.top);
    let (w, h) = (logical(width, c.dpi), logical(height, c.dpi));
    let f = &v.fonts;
    let (sky, horizon, stars) = [
        (0x413764, 0x635182, 0xffd9a6),
        (0x345272, 0x527a90, 0xacf4ed),
        (0x493f78, 0x735da6, 0xf2cbff),
        (0x5c4164, 0x976888, 0xffd49f),
        (0x2d5061, 0x42777b, 0xc2f5c7),
    ][index % 5];
    let line = h - CAPTION;
    c.round([0, 0, w, h], 12, if hot { PURPLE } else { 0xdddcea });
    c.round([1, 1, w - 2, h - 2], 11, WHITE);
    c.round([2, 2, w - 4, line - 2], 10, sky);
    c.fill([2, line - 15, w - 4, 15], sky);
    for i in 1..=15 {
        let x = 9 + (i * 37 + index as i32 * 13) % (w - 21).max(1);
        let y = 10 + (i * i * 31 + index as i32 * 7) % (line - 28).max(1);
        if (x - w / 2).abs() > 32 {
            if i % 5 == 0 {
                c.star(x, y, stars);
            } else {
                c.fill([x, y, 2, 2], 0xbab4de);
            }
        }
    }
    for i in 0..(w - 5) / 6 {
        let depth = 2 + ((i * 7 + index as i32) % 5) * 2;
        c.fill([2 + i * 6, line - depth, 6, depth], horizon);
    }
    c.fill([2, line - 3, w - 4, 3], horizon);
    if let Some(image) = &data.image {
        let mut stage = stage(width, height, c.dpi);
        let center = (stage.left + stage.right) / 2;
        let base = (stage.top + stage.bottom + image.height() as i32) / 2;
        if base + 12 < stage.bottom && image.width() as i32 + 30 < stage.right - stage.left {
            let half = (image.width() as i32 / 2 + 12).max(29);
            // A small pixel ledge aligned to the canvas, independent of UI scaling.
            for (dy, inset, color) in [(0, 0, stars), (2, 0, horizon), (4, 2, 0x272742), (6, 6, 0x272742)] {
                let r = RECT { left: center - half + inset, top: base + dy, right: center + half - inset, bottom: base + dy + 2 };
                unsafe {
                    SetDCBrushColor(c.dc, bgr(color));
                    FillRect(c.dc, &r, GetStockObject(DC_BRUSH));
                }
            }
        }
        if v.lifted() != Some(index) {
            // Pixel writes bypass the GDI viewport.
            unsafe { OffsetRect(&mut stage, area.left, area.top) };
            c.sprite(image, stage);
        }
    } else {
        let text = if matches!(data.result.get(), Some(None)) { "Unavailable" } else { "…" };
        c.text([4, 0, w - 8, line], text, f.small, WHITE, DT_CENTER);
    }
    c.text([13, line + 7, w - 62, 22], &card.name, f.bold, INK, 0);
    c.text([13, line + 29, w - 62, 21], &card.source, f.small, MUTED, 0);
    let highlight = v.settings.room && (hot || focused);
    let accent = if !v.settings.room {
        0x9895a8
    } else if highlight {
        WHITE
    } else {
        PURPLE
    };
    c.round([w - 42, h - 44, 29, 29], 15, if highlight { PURPLE } else { PALE });
    c.fill([w - 34, h - 30, 13, 2], accent);
    c.fill([w - 29, h - 35, 2, 12], accent);
}

pub(super) fn control(v: &View, item: &DRAWITEMSTRUCT) {
    let id = item.CtlID as usize;
    let flags = item.itemState;
    let selected = flags & ODS_SELECTED != 0;
    let disabled = flags & ODS_DISABLED != 0;
    let hot = !disabled && (selected || id == v.hover);
    Canvas::draw(item.hDC, item.rcItem, v.layout.dpi, |c, w, h| {
        let f = &v.fonts;
        match id {
            SOURCES => {
                c.fill([0, 0, w + 1, h + 1], SIDE);
                source(c, v, item.itemID as usize, selected, w, h);
            }
            LIBRARY | SETTINGS | ADD | EXIT | STATUS => navigation(c, v, id, hot, w, h),
            AUTO_MOVE..=EXPLORER => setting(c, v, id, hot, w, h),
            CLEAR => {
                c.fill([0, 0, w, h], WHITE);
                c.text([0, 0, w, h], "×", f.bold, if hot { PURPLE } else { MUTED }, DT_CENTER);
            }
            _ => {
                c.fill([0, 0, w + 1, h + 1], PAPER);
                let (text, bg, fg) = match id {
                    MODE => {
                        (if v.layout.single { "Grid view".into() } else { "Single view".into() }, if hot { 0xddd7ff } else { PALE }, PURPLE)
                    }
                    OPEN => ("Open sprites…".to_owned(), if hot { PALE } else { WHITE }, INK),
                    SURPRISE => ("Surprise me".to_owned(), if hot { 0x5236b1 } else { PURPLE }, WHITE),
                    REFRESH => ("Refresh".into(), if hot { PALE } else { PAPER }, PURPLE),
                    FORGET => ("Forget folder".into(), if hot { 0xffe6e6 } else { PAPER }, if hot { 0xa13746 } else { MUTED }),
                    ISSUES => (
                        if v.report { "Back to sprites".into() } else { format!("{} skipped", v.catalog.issues.len()) },
                        0xffecd1,
                        0x865027,
                    ),
                    _ => return,
                };
                let bg = if disabled { 0xe6e4ef } else { bg };
                if id == OPEN {
                    c.round([0, 0, w, h], 8, 0xdad8e7);
                    c.round([1, 1, w - 2, h - 2], 7, bg);
                } else {
                    c.round([0, 0, w, h], 8, bg);
                }
                let sparkle = id == SURPRISE && !v.layout.compact();
                if sparkle && !disabled {
                    c.star(16, h / 2 - 1, 0xffe09c);
                    c.fill([22, h / 2 - 6, 2, 2], WHITE);
                }
                let x = if sparkle { 12 } else { 0 };
                let font = match id {
                    FORGET | ISSUES | REFRESH => f.small,
                    _ if v.layout.compact() => f.small,
                    _ => f.bold,
                };
                c.text([x, 0, w - x, h], &text, font, if disabled { MUTED } else { fg }, DT_CENTER);
            }
        }
        let accent = match id {
            LIBRARY | SETTINGS | SOURCES | ADD | EXIT | STATUS => 0xc4bdee,
            SURPRISE => WHITE,
            _ => PURPLE,
        };
        c.focus(item, w, h, accent);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use sprites::{Sprite, State};

    // Render only our hidden test window, with the bundled examples. The
    // optional output directory is never inferred from the checkout.
    #[test]
    fn library_previews() {
        let output = crate::test_support::local_path("SPRITES_LIBRARY_PREVIEW");
        let mut library = Library::default();
        let browser = Browser::new(&library, Settings::default(), |_, _| Ok(())).unwrap();
        for (name, width, height) in [("Compact", 654, 413), ("Library", 872, 553), ("Folder", 940, 536)] {
            if name == "Folder" {
                browser.add_folders(&mut library, vec![std::path::absolute("examples").unwrap()]).unwrap();
                library.collections()[1].wait_for_index();
                browser.reload(&library).unwrap();
            }
            let dpi = unsafe { GetDpiForWindow(browser.hwnd) } as i32;
            let flags = SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOZORDER;
            let mut rect = RECT::default();
            unsafe {
                SetWindowPos(browser.hwnd, null_mut(), 0, 0, px(width, dpi), px(height, dpi), flags);
                GetClientRect(browser.hwnd, &mut rect);
            }
            for tile in browser.view.borrow().tiles.values() {
                assert!(tile.result.wait().is_some());
            }
            browser.animate().unwrap();
            let layout = browser.view.borrow().layout;
            let groups = library.collections().len();
            let [_, top, _, list_height] = layout.bounds(SOURCES, groups);
            assert!(top + list_height <= layout.bounds(ADD, groups)[1]);
            assert_eq!(browser.view.borrow().catalog.cards.len(), library.collections()[0].wait_for_index().entries.len());
            if let Some(folder) = &output {
                assert!(folder.is_absolute() && folder.is_dir());
                let path = folder.join(format!("{name}.png"));
                capture(browser.hwnd, rect, dpi, &path);
                assert!(path.is_file());
            }
            browser.action(SETTINGS, &library).unwrap();
            if let Some(folder) = &output {
                let name = if name == "Library" { "Settings".to_owned() } else { format!("{name}Settings") };
                capture(browser.hwnd, rect, dpi, &folder.join(format!("{name}.png")));
                browser.update(&library, Settings::online_preview(), Duration::ZERO).unwrap();
                capture(browser.hwnd, rect, dpi, &folder.join(format!("{name}Online.png")));
                browser.update(&library, Settings::default(), Duration::ZERO).unwrap();
            }
            browser.action(LIBRARY, &library).unwrap();
        }
    }

    fn capture(hwnd: HWND, rect: RECT, dpi: i32, path: &std::path::Path) {
        unsafe {
            let dest = CreateCompatibleDC(null_mut());
            assert!(!dest.is_null());
            Canvas::draw(dest, rect, dpi, |canvas, _, _| {
                SendMessageW(hwnd, WM_PRINTCLIENT, canvas.dc as usize, PRF_CLIENT as isize);
                // WM_PRINT with PRF_CHILDREN offsets controls by the invisible
                // title bar. Print each child in the parent's client coordinates.
                let mut child = GetWindow(hwnd, GW_CHILD);
                while !child.is_null() {
                    if GetWindowLongW(child, GWL_STYLE) as u32 & WS_VISIBLE != 0 {
                        let mut origin = POINT::default();
                        ClientToScreen(child, &mut origin);
                        ScreenToClient(hwnd, &mut origin);
                        let saved = SaveDC(canvas.dc);
                        SetViewportOrgEx(canvas.dc, origin.x, origin.y, null_mut());
                        SendMessageW(child, WM_PRINT, canvas.dc as usize, (PRF_CLIENT | PRF_NONCLIENT) as isize);
                        RestoreDC(canvas.dc, saved);
                    }
                    child = GetWindow(child, GW_HWNDNEXT);
                }
                GdiFlush();
                let pixels = std::slice::from_raw_parts(canvas.pixels, (canvas.stride * canvas.height) as usize);
                let rgb = pixels
                    .iter()
                    .flat_map(|pixel| {
                        let [_, r, g, b] = pixel.to_be_bytes();
                        [r, g, b]
                    })
                    .collect::<Vec<_>>();
                let out = std::fs::File::create_new(path).unwrap();
                let encoder = image::codecs::png::PngEncoder::new(out);
                image::ImageEncoder::write_image(encoder, &rgb, canvas.stride as u32, canvas.height as u32, image::ExtendedColorType::Rgb8)
                    .unwrap();
            });
            DeleteDC(dest);
        }
    }

    #[test]
    fn the_grid_preserves_native_and_pack_enlarged_pixels_across_dpi_changes() {
        for factor in [1, 2] {
            let mut data: serde_json::Value = serde_json::from_str(include_str!("../../../examples/wisp.spr")).unwrap();
            data["SPRITE_STATE_DEFAULT"]["sizeMultiplier"] = factor.to_string().into();
            let sprite =
                Sprite::from_bytes(data.to_string().as_bytes(), |_| Ok(include_bytes!("../../../examples/lights.png").to_vec())).unwrap();
            let live = sprite.play(State::Default).sample(Duration::ZERO).unwrap();
            let preview = sprite.preview();
            let first = preview.sample(Duration::ZERO);
            assert_eq!(first.image.dimensions(), (28 * factor, 23 * factor));
            assert_ne!(first.image, preview.sample(first.remaining.unwrap()).image);
            for dpi in [96, 144, 192] {
                let side = px(80, dpi);
                let mut pixels = vec![0; (side * side) as usize];
                composite(&mut pixels, side, RECT { left: 0, top: 0, right: side, bottom: side }, &first.image);
                let x = (side as u32 - live.image.width()) / 2;
                let y = (side as u32 - live.image.height()) / 2;
                for (col, row, color) in live.image.enumerate_pixels() {
                    let [r, g, b, _] = color.0;
                    assert_eq!(pixels[((row + y) * side as u32 + col + x) as usize], u32::from_be_bytes([0, r, g, b]));
                }
            }
        }
    }
}
