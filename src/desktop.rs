//! All character windows live on the message thread. Windows owns the front buffers.

mod browser;
mod drop_files;
mod info;
mod instance;
mod keyboard;
mod menu;
mod surfaces;
mod tray;

use crate::collection::{Library, Pick};
use crate::settings::{Preferences, Setting};
use crate::{Cast, Open};
use browser::{Browser, Page, Settings};
use instance::{Inbox, Request};
use keyboard::{FOCUS_CHANGED, Keyboard};
use std::cell::RefCell;
use std::collections::{HashMap, hash_map::Entry};
use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::rc::Rc;
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};
use surfaces::{Change, Watch, read_desktop};
use tray::Tray;

use anyhow::{Context, Result, ensure};
use image::RgbaImage;
use sprites::{Action, Character, Desktop, Id, PointerPress, Sample, Scene, ScreenEdges};
use sprites_relay::{Client, Connection, Endpoint};
use windows_sys::Win32::Foundation::{FreeLibrary, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WAIT_FAILED, WPARAM};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows_sys::Win32::System::Threading::{
    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateWaitableTimerExW, GetCurrentThreadId, SYNCHRONIZATION_SYNCHRONIZE, SetWaitableTimer,
    TIMER_MODIFY_STATE,
};
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, GetSystemMetricsForDpi, SetThreadDpiAwarenessContext,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetCapture, GetFocus, ReleaseCapture, SetCapture, VK_LBUTTON, VK_RBUTTON,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::{s, w};

const CLASS: *const u16 = w!("Sprites.Desktop");

unsafe extern "system" fn window_proc(hwnd: HWND, message: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match message {
        WM_MOUSEACTIVATE => {
            let cause = (lp as u32) >> 16;
            if cause == WM_LBUTTONDOWN { MA_ACTIVATE as LRESULT } else { MA_NOACTIVATE as LRESULT }
        }
        WM_SETFOCUS | WM_KILLFOCUS => {
            unsafe { PostMessageW(null_mut(), FOCUS_CHANGED, message as usize, hwnd as isize) };
            0
        }
        WM_CLOSE => {
            // The owner drops hidden windows after dispatch, including their backing bitmaps.
            unsafe { ShowWindow(hwnd, SW_HIDE) };
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wp, lp) },
    }
}

struct Window {
    hwnd: HWND,
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    bits: *mut [u8; 4],
    size: SIZE,
}

struct Placement {
    hwnd: HWND,
    after: HWND,
    position: POINT,
    flags: u32,
}

// Keep outgoing windows alive until Windows can hide them in the same pass
// as the rest of the cast. Destroying visible windows one by one is expensive.
#[derive(Default)]
struct WindowBatch {
    changes: Vec<Placement>,
    closing: Vec<Window>,
}

impl WindowBatch {
    fn place(&mut self, hwnd: HWND, position: POINT, after: HWND, flags: u32) {
        let flags = flags | SWP_NOSIZE | SWP_NOACTIVATE;
        self.changes.push(Placement { hwnd, after, position, flags });
    }

    fn move_to(&mut self, hwnd: HWND, position: POINT) {
        self.place(hwnd, position, null_mut(), SWP_NOZORDER);
    }

    fn show(&mut self, hwnd: HWND, position: POINT, after: HWND) {
        let order = if after.is_null() { SWP_NOZORDER } else { 0 };
        self.place(hwnd, position, after, SWP_SHOWWINDOW | order);
    }

    fn hide(&mut self, hwnd: HWND) {
        self.place(hwnd, POINT::default(), null_mut(), SWP_NOMOVE | SWP_NOZORDER | SWP_HIDEWINDOW);
    }

    fn close(&mut self, window: Window) {
        self.hide(window.hwnd);
        self.closing.push(window);
    }

    fn remove(&mut self, layer: &mut Option<Window>) {
        if let Some(window) = layer.take() {
            self.close(window);
        }
    }

    fn apply(self) -> Result<()> {
        let changes = &self.changes;
        if changes.len() > 1 {
            let mut batch = unsafe { BeginDeferWindowPos(changes.len() as i32) };
            for &Placement { hwnd, after, position, flags } in changes {
                if batch.is_null() {
                    break;
                }
                batch = unsafe { DeferWindowPos(batch, hwnd, after, position.x, position.y, 0, 0, flags) };
            }
            if !batch.is_null() && unsafe { EndDeferWindowPos(batch) } != 0 {
                return Ok(());
            }
        }
        // Repeat absolute positions individually if Windows could not commit the batch.
        for &Placement { hwnd, after, position, flags } in changes {
            if unsafe { SetWindowPos(hwnd, after, position.x, position.y, 0, 0, flags) } == 0 {
                return Err(io::Error::last_os_error()).context("placing sprite window");
            }
        }
        Ok(())
    }
}

impl Window {
    fn new(class: *const u16, position: POINT, size: SIZE, extra_style: u32) -> io::Result<Self> {
        let style = WS_EX_LAYERED | WS_EX_TOOLWINDOW | extra_style;
        let mut window = Self {
            hwnd: unsafe {
                CreateWindowExW(
                    style,
                    class,
                    w!("Sprites"),
                    WS_POPUP,
                    position.x,
                    position.y,
                    size.cx,
                    size.cy,
                    null_mut(),
                    null_mut(),
                    GetModuleHandleW(null()),
                    null(),
                )
            },
            dc: null_mut(),
            bitmap: null_mut(),
            previous: null_mut(),
            bits: null_mut(),
            size,
        };
        if window.hwnd.is_null() {
            return Err(io::Error::last_os_error());
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size.cx,
                biHeight: -size.cy, // top-down scanlines
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            window.dc = CreateCompatibleDC(null_mut());
            if window.dc.is_null() {
                return Err(io::Error::last_os_error());
            }
            let mut bits = null_mut();
            window.bitmap = CreateDIBSection(window.dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if window.bitmap.is_null() || bits.is_null() {
                return Err(io::Error::last_os_error());
            }
            window.bits = bits.cast();
            window.previous = SelectObject(window.dc, window.bitmap);
            if window.previous.is_null() {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(window)
    }

    // Match the sprite's band and let clicks through every decorative pixel.
    fn behind(&self, position: POINT, size: SIZE, batch: &mut WindowBatch) -> io::Result<Self> {
        let top = unsafe { GetWindowLongW(self.hwnd, GWL_EXSTYLE) } as u32 & WS_EX_TOPMOST;
        let layer = Self::new(w!("STATIC"), position, size, top | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT)?;
        batch.show(layer.hwnd, position, self.hwnd);
        Ok(layer)
    }

    fn upload(&mut self, image: &RgbaImage, opacity: u8, shadow: bool) -> Result<()> {
        ensure!(image.dimensions() == (self.size.cx as u32, self.size.cy as u32), "wrong frame dimensions");
        // The top-down 32-bit DIB has one tightly packed BGRA word per pixel.
        // It is selected only in this DC and never accessed from another thread.
        let len = self.size.cx as usize * self.size.cy as usize;
        let pixels = unsafe { std::slice::from_raw_parts_mut(self.bits, len) };
        for (target, pixel) in pixels.iter_mut().zip(image.pixels()) {
            let [r, g, b, a] = pixel.0;
            // The shadow follows the frame's alpha, including holes and translucent details.
            *target = if shadow { [0, 0, 0, a / 4] } else { [b, g, r, a] };
        }
        let blend =
            BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: opacity, AlphaFormat: AC_SRC_ALPHA as u8 };
        let ok =
            unsafe { UpdateLayeredWindow(self.hwnd, null_mut(), null(), &self.size, self.dc, &POINT::default(), 0, &blend, ULW_ALPHA) };
        if ok == 0 {
            return Err(io::Error::last_os_error()).context("updating layered window");
        }
        Ok(())
    }

    fn release_pointer(&self) {
        if !self.hwnd.is_null() && unsafe { GetCapture() } == self.hwnd {
            unsafe { ReleaseCapture() };
        }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        self.release_pointer();
        unsafe {
            if !self.previous.is_null() {
                SelectObject(self.dc, self.previous);
            }
            if !self.bitmap.is_null() {
                DeleteObject(self.bitmap);
            }
            if !self.dc.is_null() {
                DeleteDC(self.dc);
            }
            if !self.hwnd.is_null() {
                DestroyWindow(self.hwnd);
            }
        }
    }
}

struct View {
    window: Window,
    shadow: Option<Window>,
    trail: Option<Window>,
    position: (i32, i32),
    last: Option<(Arc<RgbaImage>, u8)>,
}

fn pointer_press(point: POINT, dpi: u32) -> PointerPress {
    let distance = |metric| unsafe { GetSystemMetricsForDpi(metric, dpi) }.max(1) as u32;
    PointerPress { position: (point.x, point.y), threshold: (distance(SM_CXDRAG), distance(SM_CYDRAG)) }
}

impl Window {
    fn pointer(&self, position: (i32, i32), character: &mut Character, message: &MSG, desktop: &Desktop, now: Duration) {
        if message.message == WM_LBUTTONDOWN {
            unsafe { SetCapture(self.hwnd) };
            let press = pointer_press(message.pt, unsafe { GetDpiForWindow(self.hwnd) });
            character.press_displayed(press, position, now);
        } else if message.message == WM_LBUTTONUP && character.held() {
            character.release((message.pt.x, message.pt.y), desktop, now);
            self.release_pointer();
        }
    }

    fn track_drag(&self, character: &mut Character, desktop: &Desktop, now: Duration, cursor: Option<(i32, i32)>) {
        let Some(point) = cursor.filter(|_| unsafe { GetCapture() == self.hwnd }) else {
            character.cancel(desktop, now);
            self.release_pointer();
            return;
        };
        let button = if unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0 { VK_RBUTTON } else { VK_LBUTTON };
        if unsafe { GetAsyncKeyState(button.into()) } < 0 {
            character.drag(point, desktop, now);
        } else {
            character.release(point, desktop, now);
            self.release_pointer();
        }
    }
}

impl View {
    fn new(position: (i32, i32), image: &RgbaImage, style: u32) -> Result<Self> {
        let size = SIZE { cx: image.width() as i32, cy: image.height() as i32 };
        let window = Window::new(CLASS, POINT { x: position.0, y: position.1 }, size, style).context("creating sprite window")?;
        Ok(Self { window, shadow: None, trail: None, position, last: None })
    }

    fn preview(&mut self, position: (i32, i32), image: Arc<RgbaImage>, shadows: bool) -> Result<()> {
        let mut batch = WindowBatch::default();
        let sample = Sample { image, opacity: 255, remaining: None };
        self.draw(position, sample, &[], false, shadows, &mut batch)?;
        batch.apply()
    }

    fn close(mut self, batch: &mut WindowBatch) {
        batch.remove(&mut self.shadow);
        batch.remove(&mut self.trail);
        batch.close(self.window);
    }

    fn covered(fullscreen: &[RECT], x: i32, y: i32, size: SIZE) -> bool {
        fullscreen.iter().any(|r| x < r.right && x + size.cx > r.left && y < r.bottom && y + size.cy > r.top)
    }

    fn draw_trail(&mut self, scene: &Scene, id: Id, fullscreen: &[RECT], batch: &mut WindowBatch) -> Result<()> {
        let Some(((x, y), image)) = scene.stardust(id) else {
            batch.remove(&mut self.trail);
            return Ok(());
        };
        let size = SIZE { cx: image.width() as i32, cy: image.height() as i32 };
        if Self::covered(fullscreen, x, y, size) {
            batch.remove(&mut self.trail);
            return Ok(());
        }
        // A fast solo wrap can start another trail on a different edge before this one fades.
        if self.trail.as_ref().is_some_and(|w| w.size.cx != size.cx || w.size.cy != size.cy) {
            batch.remove(&mut self.trail);
        }
        let trail = match &mut self.trail {
            Some(window) => {
                batch.move_to(window.hwnd, POINT { x, y });
                window
            }
            None => self.trail.insert(self.window.behind(POINT { x, y }, size, batch)?),
        };
        trail.upload(&image, 255, false)
    }

    // Upload only changed artwork. Commit both positions together, even on a pose change.
    fn draw(
        &mut self,
        (x, y): (i32, i32),
        sample: Sample,
        fullscreen: &[RECT],
        redraw: bool,
        shadows: bool,
        batch: &mut WindowBatch,
    ) -> Result<()> {
        let size = self.window.size;
        if Self::covered(fullscreen, x, y, size) {
            batch.remove(&mut self.shadow);
            batch.remove(&mut self.trail);
            if self.last.take().is_some() {
                self.window.release_pointer();
                batch.hide(self.window.hwnd);
            }
            return Ok(());
        }
        let Sample { image, opacity, .. } = sample;
        let moved = redraw || self.position != (x, y);
        self.position = (x, y);
        let changed = redraw || self.last.as_ref().is_none_or(|(previous, alpha)| !Arc::ptr_eq(previous, &image) || *alpha != opacity);
        if changed {
            self.window.upload(&image, opacity, false)?;
        }
        if self.last.is_none() {
            batch.show(self.window.hwnd, POINT { x, y }, null_mut());
        } else if moved {
            batch.move_to(self.window.hwnd, POINT { x, y });
        }

        let offset = POINT { x: x + 3, y: y + 2 };
        if !shadows || Self::covered(fullscreen, offset.x, offset.y, size) {
            batch.remove(&mut self.shadow);
        } else if let Some(shadow) = &mut self.shadow {
            if changed {
                shadow.upload(&image, opacity, true)?;
            }
            if moved {
                batch.move_to(shadow.hwnd, offset);
            }
        } else {
            let mut shadow = self.window.behind(offset, size, batch)?;
            shadow.upload(&image, opacity, true)?;
            self.shadow = Some(shadow);
        }
        self.last = Some((image, opacity));
        Ok(())
    }
}

// New launches use the same placement and seeding as the first, continuing
// across the work area so repeated launches don't pile up in the same spot.
#[derive(Default)]
struct Arrivals {
    offset: i32,
    count: u64,
}

impl Arrivals {
    fn add(&mut self, scene: &mut Scene, cast: Cast, work: RECT) {
        let positions = self.positions(&cast, work);
        for (sprite, position) in cast.sprites.iter().zip(positions) {
            let seed = cast.seed.map(|s| s.wrapping_add(self.count));
            self.count += 1;
            if cast.origin.is_some() {
                scene.place(sprite, position, seed);
            } else {
                scene.add(sprite, position, cast.pose, seed);
            }
        }
    }

    fn positions(&mut self, cast: &Cast, work: RECT) -> Vec<(i32, i32)> {
        if let Some(origin) = cast.origin {
            return vec![origin; cast.sprites.len()];
        }
        let available = work.bottom - work.top;
        let preferred = if cast.pose.is_some() { work.bottom - 32 } else { work.top + available / 4 };
        let mut positions = Vec::with_capacity(cast.sprites.len());
        // Lay out whole rows before choosing the baseline. For a big group,
        // use more of the work area and tighten gaps before allowing overlap.
        for gap in [16, 4, 0] {
            positions.clear();
            let left = work.left + gap * 2;
            let mut x = left + self.offset;
            let mut row = 0;
            let mut tallest = 0;
            for sprite in &cast.sprites {
                let (width, height) = sprite.dimensions();
                let (width, height) = (width as i32, height as i32);
                if x + width > work.right {
                    x = left;
                    if tallest != 0 {
                        row += tallest + gap;
                        tallest = 0;
                    }
                }
                positions.push((x, row + height));
                tallest = tallest.max(height);
                x += width + gap;
            }
            let depth = row + tallest;
            if depth > available && gap > 0 {
                continue;
            }
            self.offset = x - left;
            let baseline = preferred.max(work.top + depth);
            for ((_, y), sprite) in positions.iter_mut().zip(&cast.sprites) {
                if depth <= available {
                    *y = baseline - *y;
                } else {
                    // Even tightly packed rows cannot fit. Distribute the overlap
                    // across the screen instead of piling every overflow row at the top.
                    let h = sprite.dimensions().1 as i32;
                    let space = (available - h).max(0);
                    *y = work.top + (i64::from(depth - *y) * i64::from(space) / i64::from((depth - h).max(1))) as i32;
                }
            }
            break;
        }
        positions
    }
}

fn work_area() -> io::Result<RECT> {
    let mut work = RECT::default();
    if unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, (&raw mut work).cast(), 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(work)
}

// Windows owns the message loop during a title-bar drag. Both loops advance
// and present the same scene on the same thread and clock.
struct World {
    client: Client,
    views: HashMap<Id, View>,
    always_on_top: bool,
    shadows: bool,
    fullscreen: Vec<RECT>,
    watch: Watch,
    clock: DisplayClock,
    start: Instant,
}

impl Drop for World {
    fn drop(&mut self) {
        let mut batch = WindowBatch::default();
        for (_, view) in self.views.drain() {
            view.close(&mut batch);
        }
        let _ = batch.apply();
    }
}

impl World {
    fn set_always_on_top(&mut self, enabled: bool) -> Result<()> {
        let apply = |top| {
            let after = if top { HWND_TOPMOST } else { HWND_NOTOPMOST };
            // Changing bands can reorder windows. Reunite each sprite with its layers afterward.
            let mut layers = WindowBatch::default();
            let mut pairs = WindowBatch::default();
            for view in self.views.values() {
                layers.place(view.window.hwnd, POINT::default(), after, SWP_NOMOVE);
                for layer in view.shadow.iter().chain(&view.trail) {
                    layers.place(layer.hwnd, POINT::default(), after, SWP_NOMOVE);
                    pairs.place(layer.hwnd, POINT::default(), view.window.hwnd, SWP_NOMOVE);
                }
            }
            layers.apply()?;
            pairs.apply()
        };
        if let Err(error) = apply(enabled) {
            let _ = apply(self.always_on_top);
            return Err(error).context("Could not change Always on top");
        }
        self.always_on_top = enabled;
        Ok(())
    }

    // Return the character whose menu should open after releasing the scene borrow.
    fn input(&mut self, message: &MSG, keyboard: &mut Keyboard) -> Option<Id> {
        let Self { client, views, start, .. } = self;
        let key = matches!(message.message, WM_KEYDOWN | WM_KEYUP | WM_SYSKEYUP);
        let now = start.elapsed();
        if key || matches!(message.message, FOCUS_CHANGED | WM_LBUTTONDOWN | WM_RBUTTONUP) {
            let focused = unsafe { GetFocus() };
            // A transfer can deliver a delayed focus notification from the previous owner.
            let stale = message.message == FOCUS_CHANGED && !focused.is_null() && message.lParam != focused as isize;
            if !stale && (!key || message.hwnd == focused) {
                let owner = views.iter().find(|(_, v)| v.window.hwnd == focused).map(|(id, _)| *id);
                client.advance(now);
                keyboard.handle(&mut client.scene, owner, message);
            }
        }
        if matches!(message.message, WM_LBUTTONDOWN | WM_LBUTTONUP | WM_LBUTTONDBLCLK | WM_RBUTTONUP)
            && let Some((id, view)) = views.iter().find(|(_, v)| v.window.hwnd == message.hwnd)
        {
            if message.message == WM_RBUTTONUP {
                return Some(*id);
            } else if message.message == WM_LBUTTONDBLCLK {
                client.advance(now);
                client.scene.destroy(*id);
                view.window.release_pointer();
            } else if let Some((body, desktop)) = client.scene.input(*id) {
                view.window.pointer(view.position, body, message, desktop, now);
            }
        }
        None
    }

    // A display change can move a native window without changing the scene's
    // position. Redraw even a single-frame sprite after that snapshot.
    fn advance(&mut self, library: HWND, change: Change, now: Duration) -> bool {
        let Self { client, views, fullscreen, watch, .. } = self;
        let mut redraw = false;
        if change >= Change::Displays && self.clock.stopped() {
            self.clock = DisplayClock::start();
        }
        if let Some((desktop, covered, changed)) = watch.refresh(change, now, || read_desktop(library)) {
            redraw = changed;
            *fullscreen = covered;
            client.advance(now);
            client.scene.relayout(desktop);
        }
        let scene = &mut client.scene;
        // A single physical sample drives both the grab and any other characters
        // attracted to it. Normal play never polls the pointer outside a grab.
        let mut point = POINT::default();
        let cursor = (scene.needs_cursor() && unsafe { GetCursorPos(&mut point) } != 0).then_some((point.x, point.y));
        scene.set_cursor(cursor);
        for (id, view) in views.iter() {
            if view.last.is_some() && unsafe { IsWindowVisible(view.window.hwnd) } == 0 {
                scene.remove(*id);
            } else if scene.get(*id).is_some_and(Character::held)
                && let Some((body, desktop)) = scene.input(*id)
            {
                view.window.track_drag(body, desktop, now, cursor);
            }
        }
        client.advance(now);
        redraw
    }

    fn present(&mut self, elapsed: Duration, redraw: bool) -> Result<Option<Duration>> {
        let Self { client, views, fullscreen, .. } = self;
        let scene = &client.scene;
        // A compositor wake replaces continuous motion deadlines. Never defer
        // queued network work, and keep a timeout if a nested loop eats the wake.
        let refresh = scene.in_motion() && self.clock.request();
        let mut wake = if client.connection_pending() {
            Some(elapsed)
        } else {
            refresh.then_some(elapsed + Duration::from_millis(DisplayClock::TIMEOUT_MS.into()))
        };
        let style = if self.always_on_top { WS_EX_TOPMOST } else { 0 };
        let mut batch = WindowBatch::default();
        for (_, view) in views.extract_if(|id, _| scene.get(*id).is_none()) {
            view.close(&mut batch);
        }
        for (id, position, sample) in scene.display_frames(refresh) {
            let view = match views.entry(id) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => entry.insert(View::new(position, &sample.image, style)?),
            };
            if !refresh && let Some(remaining) = sample.remaining {
                let deadline = elapsed + remaining;
                wake = Some(wake.map_or(deadline, |time| time.min(deadline)));
            }
            view.draw(position, sample, fullscreen, redraw, self.shadows, &mut batch)?;
            if view.last.is_some() {
                view.draw_trail(scene, id, fullscreen, &mut batch)?;
            }
        }
        batch.apply()?;
        Ok(wake)
    }

    fn finished(&self) -> bool {
        self.views.is_empty() && self.client.connection() == Connection::Offline
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Command {
    Apply(Id, Action),
    Info(Id),
    Setting(Setting),
    Offline,
    Relay,
    AutoMove(bool),
    AlwaysOnTop(bool),
    Shadows(bool),
    SpriteLimit(usize),
    Settings,
    Open,
    Explorer,
    CloseBrowser,
    AddFolder,
    ForgetFolder(usize),
    Refresh(usize),
    Invite(Pick),
    Place(Pick, (i32, i32)),
    Farewell(Id),
    Remove(Id),
    RemoveType(Id),
    Quit,
}

struct Session {
    tray: Tray,
    relay: Option<Endpoint>,
    browser: Option<Rc<Browser>>,
    info: Option<info::Info>,
    inbox: Inbox,
    preferences: Preferences,
    library: Library,
    keyboard: Keyboard,
}

impl Session {
    fn join(client: &mut Client, relay: Option<&Endpoint>) -> Result<()> {
        let endpoint = match relay {
            Some(address) => address.clone(),
            None => "wss://relay.sprites.apu.software/v2".parse()?,
        };
        let ui = unsafe { GetCurrentThreadId() };
        client.start_relay(endpoint, move || {
            // Wake the message loop even when the last sprite is on another desktop.
            unsafe { PostThreadMessageW(ui, WM_NULL, 0, 0) };
        })
    }

    fn save_folders(&mut self) -> Result<()> {
        self.preferences.set_folders(self.library.folders()).context("Could not save the collection folders")
    }

    fn add_folders(&mut self, folders: Vec<PathBuf>) -> Result<()> {
        if let Some(browser) = &self.browser {
            browser.add_folders(&mut self.library, folders)?;
            self.save_folders()?;
        }
        Ok(())
    }

    fn accept_drop(&mut self, selection: drop_files::Selection) -> Result<()> {
        if !selection.packs.is_empty() {
            self.inbox.open(Request::Open(selection.packs))?;
        }
        if !selection.folders.is_empty() {
            self.add_folders(selection.folders)?;
        }
        Ok(())
    }

    fn command(&mut self, handle: &Rc<RefCell<World>>, command: Command) -> Result<()> {
        let mut world = handle.borrow_mut();
        let client = &mut world.client;
        let scene = &mut client.scene;
        match command {
            Command::Apply(id, action) => scene.perform(id, action),
            Command::Info(id) => {
                if let Some(body) = scene.get(id) {
                    let info = info::Info::new(&body.sprite(), &self.library)?;
                    info.show();
                    self.info = Some(info);
                }
            }
            Command::Farewell(id) => scene.destroy(id),
            Command::Remove(id) => scene.remove(id),
            Command::RemoveType(id) => scene.remove_type(id),
            Command::Setting(setting) => {
                if let Setting::Edges(edges) = setting {
                    client.choose_edges(edges);
                    if edges == ScreenEdges::Bounce && self.relay.is_none() && self.preferences.online() == Some(true) {
                        self.preferences.set_online(false).context("Could not save the network choice")?;
                    }
                }
                self.preferences.change(&mut client.scene, setting).context("Setting applied but could not be saved")?;
            }
            Command::Offline | Command::Relay => {
                let online = matches!(command, Command::Relay);
                if !online {
                    client.disconnect();
                } else if client.connection() == Connection::Offline {
                    Self::join(client, self.relay.as_ref())?;
                }
                if self.relay.is_none() {
                    self.preferences.set_online(online).context("Could not save the network choice")?;
                }
            }
            Command::AutoMove(enabled) => {
                scene.set_auto_move(enabled);
                self.preferences.set_auto_move(enabled).context("Auto move applied but could not be saved")?;
            }
            Command::AlwaysOnTop(enabled) => {
                world.set_always_on_top(enabled)?;
                self.preferences.set_always_on_top(enabled).context("Always on top applied but could not be saved")?;
            }
            Command::Shadows(enabled) => {
                world.shadows = enabled;
                self.preferences.set_shadows(enabled).context("Shadows applied but could not be saved")?;
            }
            Command::SpriteLimit(limit) => {
                if scene.sprite_limit() != limit {
                    scene.set_sprite_limit(limit);
                    self.preferences.set_sprite_limit(scene.sprite_limit()).context("Sprite limit applied but could not be saved")?;
                }
            }
            Command::Settings => {
                drop(world);
                self.show(handle, Page::Settings)?;
            }
            Command::CloseBrowser => self.browser = None,
            Command::Explorer => self.tray.explorer()?,
            Command::Open => {
                if let Some(browser) = &self.browser
                    && let Some(sprites) = menu::choose_sprites(browser.hwnd)?
                {
                    self.inbox.open(Request::Open(sprites))?;
                }
            }
            Command::AddFolder => {
                if let Some(browser) = &self.browser
                    && let Some(folder) = menu::choose_folder(browser.hwnd)?
                {
                    ensure!(sprites_windows::local(&folder), "Choose a local collection folder");
                    self.add_folders(vec![folder])?;
                }
            }
            Command::ForgetFolder(id) => {
                self.library.forget(id);
                if let Some(browser) = &self.browser {
                    browser.select(&self.library, None)?;
                }
                self.save_folders()?;
            }
            Command::Refresh(id) => {
                self.library.refresh(id)?;
                if let Some(browser) = &self.browser {
                    browser.reload(&self.library)?;
                }
            }
            Command::Invite(pick) => self.inbox.open(Request::Open(vec![self.library.select(pick)?]))?,
            Command::Place(pick, origin) => self.inbox.open(Request::Place(self.library.select(pick)?, origin))?,
            Command::Quit => unsafe { PostQuitMessage(0) },
        }
        Ok(())
    }

    fn show(&mut self, handle: &Rc<RefCell<World>>, page: Page) -> Result<()> {
        self.keyboard = Keyboard::default();
        handle.borrow_mut().client.scene.control(None);
        if self.browser.is_none() {
            let shared = Rc::clone(handle);
            let settings = Settings::read(&handle.borrow(), self.relay.as_ref());
            self.browser = Some(Browser::new(&self.library, settings, move |hwnd, moved| {
                // A nested callback must not interrupt an active scene update.
                if let Ok(mut world) = shared.try_borrow_mut() {
                    let elapsed = world.start.elapsed();
                    let change = if moved { Change::Windows } else { Change::None };
                    let redraw = world.advance(hwnd, change, elapsed);
                    world.present(elapsed, redraw)?;
                }
                Ok(())
            })?);
        }
        if let Some(browser) = &self.browser {
            browser.show(page)?;
        }
        Ok(())
    }

    fn menu(&mut self, handle: &Rc<RefCell<World>>, target: Option<Id>, owner: HWND, point: POINT) {
        let mut world = handle.borrow_mut();
        let opened = Instant::now();
        let World { client, start, .. } = &mut *world;
        client.advance(opened - *start);
        let selection = if let Some(id) = target {
            if client.scene.get(id).is_none() {
                return;
            }
            menu::show(&client.scene, id, owner, point)
        } else {
            self.keyboard = Keyboard::default();
            client.scene.control(None);
            self.tray.menu(point)
        };
        drop(world);
        let result = match selection {
            Ok(Some(command)) => self.command(handle, command),
            Ok(None) => Ok(()),
            Err(error) => Err(error.into()),
        };
        if let Err(error) = result {
            menu::warn(owner, &error);
        }
        // Exclude time in the native menu from the scene clock.
        handle.borrow_mut().start += opened.elapsed();
    }
}

/// Explorer has no terminal in which to report a failed launch.
pub fn open_files(paths: Vec<PathBuf>) -> Result<()> {
    Open::from_shell(paths).and_then(|open| run(open, None, &[], None)).inspect_err(|error| menu::warn(null_mut(), error))
}

fn register_sprite_windows() -> Result<HINSTANCE> {
    unsafe {
        // Work in physical desktop pixels, including on monitors with different DPI settings.
        if SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).is_null() {
            return Err(io::Error::last_os_error()).context("selecting physical pixel coordinates");
        }
        let module = GetModuleHandleW(null());
        let class = WNDCLASSW {
            style: CS_DBLCLKS,
            lpfnWndProc: Some(window_proc),
            hInstance: module,
            hCursor: LoadCursorW(null_mut(), IDC_HAND),
            lpszClassName: CLASS,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(io::Error::last_os_error()).context("initializing desktop");
        }
        Ok(module)
    }
}

// Windows 11 can wake us at the compositor cadence. Keep the blocking wait
// off the message thread so a grab or a relay arrival never waits for a frame.
#[derive(Default)]
struct DisplayClock {
    requests: Option<mpsc::SyncSender<()>>,
    worker: Option<thread::JoinHandle<()>>,
}

impl DisplayClock {
    const TIMEOUT_MS: u32 = 50;

    fn start() -> Self {
        let ui = unsafe { GetCurrentThreadId() };
        let (requests, frames) = mpsc::sync_channel(1);
        let worker = thread::Builder::new().name("sprite refresh".into()).spawn(move || {
            // Resolve dynamically so older systems keep the normal one-shot timer.
            let library = unsafe { LoadLibraryExW(w!("dcomp.dll"), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
            if !library.is_null() {
                if let Some(address) = unsafe { GetProcAddress(library, s!("DCompositionWaitForCompositorClock")) } {
                    type Wait = unsafe extern "system" fn(u32, *const HANDLE, u32) -> u32;
                    let wait = unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, Wait>(address) };
                    while frames.recv().is_ok() {
                        if unsafe { wait(0, null(), Self::TIMEOUT_MS) } != 0 {
                            break;
                        }
                        unsafe { PostThreadMessageW(ui, WM_NULL, 0, 0) };
                    }
                }
                unsafe { FreeLibrary(library) };
            }
            // Release any initial request immediately if the API is unavailable.
            drop(frames);
            unsafe { PostThreadMessageW(ui, WM_NULL, 0, 0) };
        });
        Self { requests: Some(requests), worker: worker.ok() }
    }

    fn stopped(&self) -> bool {
        self.worker.as_ref().is_none_or(thread::JoinHandle::is_finished)
    }

    fn request(&self) -> bool {
        // Coalesce input and timer wakes that arrive within one display frame.
        self.requests.as_ref().is_some_and(|sender| !matches!(sender.try_send(()), Err(mpsc::TrySendError::Disconnected(()))))
    }
}

impl Drop for DisplayClock {
    fn drop(&mut self) {
        self.requests.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

// Short motion deadlines can fall between two ordinary Windows timer ticks.
// A private one-shot leaves idle waits and the system timer resolution alone.
struct FrameTimer(Option<OwnedHandle>);

impl FrameTimer {
    fn new() -> Self {
        let access = TIMER_MODIFY_STATE | SYNCHRONIZATION_SYNCHRONIZE;
        let timer = unsafe { CreateWaitableTimerExW(null(), null(), CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, access) };
        Self((!timer.is_null()).then(|| unsafe { OwnedHandle::from_raw_handle(timer) }))
    }

    fn arm(&self, ms: u32) -> Option<HANDLE> {
        if !(1..16).contains(&ms) {
            return None;
        }
        let timer = self.0.as_ref()?.as_raw_handle();
        let due = -10_000 * i64::from(ms); // Relative deadline in 100 ns units.
        (unsafe { SetWaitableTimer(timer, &due, 0, None, null(), 0) } != 0).then_some(timer)
    }

    fn wait(&self, delay: Option<Duration>) -> io::Result<()> {
        let timeout = delay.map_or(u32::MAX, |d| d.as_nanos().div_ceil(1_000_000).min(u128::from(u32::MAX - 1)) as u32);
        // Keep the ordinary timeout as a fallback if a precise timer isn't available.
        let timer = self.arm(timeout);
        let count = u32::from(timer.is_some());
        if unsafe { MsgWaitForMultipleObjectsEx(count, timer.as_slice().as_ptr(), timeout, QS_ALLINPUT, MWMO_INPUTAVAILABLE) }
            == WAIT_FAILED
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

/// Join the existing scene or run it until the last window closes or the time limit expires.
pub fn run(open: Open, duration: Option<Duration>, overrides: &[Setting], relay: Option<Endpoint>) -> Result<()> {
    let Some((inbox, first)) = Inbox::start(open, relay.is_some())? else {
        return Ok(());
    };
    let module = register_sprite_windows()?;

    // EnumWindows can return zero on an otherwise empty desktop.
    let tray = Tray::new(module).context("creating the notification area window")?;
    let watch = Watch::new();
    let (desktop, fullscreen) = read_desktop(null_mut())?;
    let mut scene = Scene::new(desktop);
    let preferences = Preferences::load(Preferences::local_path(), &mut scene, overrides);
    first.check_room(&scene)?;
    let always_on_top = preferences.always_on_top();
    let shadows = preferences.shadows();
    let mut library = Library::default();
    for path in preferences.folders().filter(|path| sprites_windows::drive(path).is_some()) {
        if let Err(error) = library.add(path.to_owned()) {
            eprintln!("Could not start collection scan: {error}");
        }
    }
    let mut arrivals = Arrivals::default();
    let mut work = work_area()?;
    library.remember(&first.sprites);
    arrivals.add(&mut scene, first, work);

    let mut client = Client::new(scene);
    let bounce = overrides.iter().rev().find(|s| matches!(s, Setting::Edges(_))) == Some(&Setting::Edges(ScreenEdges::Bounce));
    let online = preferences.online() == Some(true) && !bounce;
    if relay.is_some() || online {
        Session::join(&mut client, relay.as_ref())?;
    }
    let world = Rc::new(RefCell::new(World {
        client,
        views: HashMap::new(),
        always_on_top,
        shadows,
        fullscreen,
        watch,
        clock: DisplayClock::start(),
        start: Instant::now(),
    }));
    let mut session = Session { tray, relay, browser: None, info: None, inbox, preferences, library, keyboard: Keyboard::default() };
    let timer = FrameTimer::new();

    loop {
        let mut message = MSG::default();
        while unsafe { PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) } != 0 {
            if message.message == WM_QUIT {
                return Ok(());
            }
            if let Some(activation) = session.tray.activation(&message) {
                match activation {
                    tray::Activation::Library => {
                        if let Err(error) = session.show(&world, Page::Library) {
                            menu::warn(session.tray.hwnd, &error);
                        }
                    }
                    tray::Activation::Menu(point) => session.menu(&world, None, session.tray.hwnd, point),
                }
                continue;
            }
            if session.info.as_ref().is_some_and(|info| info.handle(&message)) {
                continue;
            }
            if let Some(browser) = &session.browser
                && browser.owns(message.hwnd)
            {
                let owner = browser.hwnd;
                let opened = Instant::now();
                let action = browser.handle(&message, &session.library);
                let modal = matches!(action, Ok(Some(Command::AddFolder | Command::Open)));
                let result = match action {
                    Ok(Some(command)) => session.command(&world, command),
                    Ok(None) => Ok(()),
                    Err(error) => Err(error),
                };
                if let Err(error) = result {
                    menu::warn(owner, &error);
                    world.borrow_mut().start += opened.elapsed();
                } else if modal {
                    world.borrow_mut().start += opened.elapsed();
                }
                continue;
            }
            let target = world.borrow_mut().input(&message, &mut session.keyboard);
            if target.is_some() {
                session.menu(&world, target, message.hwnd, message.pt);
                continue;
            }
            unsafe { DispatchMessageW(&message) };
        }
        if session.info.as_ref().is_some_and(info::Info::closed) {
            session.info = None;
        }
        // A drop can arrive through a nested Windows message loop. Apply the
        // copied paths here, outside the callback and before advancing the scene.
        while let Some(browser) = &session.browser
            && let Some(selection) = browser.take_drop()
        {
            let owner = browser.hwnd;
            if let Err(error) = selection.and_then(|drop| session.accept_drop(drop)) {
                let opened = Instant::now();
                menu::warn(owner, &error);
                world.borrow_mut().start += opened.elapsed();
            }
        }
        let mut current = world.borrow_mut();
        let elapsed = current.start.elapsed();
        if duration.is_some_and(|limit| elapsed >= limit) {
            return Ok(());
        }
        let library = session.browser.as_ref().map_or(null_mut(), |browser| browser.hwnd);
        let change = Change::take();
        if change == Change::Resume {
            // Releases while the computer sleeps need not reach the focused window.
            session.keyboard.release_keys(&mut current.client.scene);
            if !unsafe { GetCapture() }.is_null() {
                unsafe { ReleaseCapture() };
            }
        }
        let redraw = current.advance(library, change, elapsed);
        let World { client, watch, start, .. } = &mut *current;
        let result = client.poll_with(|hash, flight| {
            if let Some(path) = session.library.visitor(hash) {
                // Like any one-way throw, a busy receiver can decline.
                let _ = session.inbox.open(Request::Visit(path.to_owned(), flight));
            }
        });
        if let Err(error) = result
            && client.connection() != Connection::Connecting
        {
            session.tray.notice(&format!("Connection stopped. {error}"));
        }
        session.tray.update(client.connection());
        let scene = &mut client.scene;
        match session.inbox.receive(scene) {
            Ok(Some(cast)) => {
                work = work_area().unwrap_or(work);
                session.library.remember(&cast.sprites);
                arrivals.add(scene, cast, work);
            }
            Ok(None) => {}
            Err(error) => {
                let opened = Instant::now();
                menu::warn(session.tray.hwnd, &error);
                *start += opened.elapsed();
            }
        }
        let mut wake = duration.into_iter().chain(watch.deadline()).min();
        if let Some(browser) = &session.browser {
            match browser.update(&session.library, Settings::read(&current, session.relay.as_ref()), elapsed) {
                Ok(Some(deadline)) => wake = Some(wake.map_or(deadline, |other| other.min(deadline))),
                Ok(None) => {}
                Err(error) => {
                    session.browser = None;
                    menu::warn(session.tray.hwnd, &error);
                }
            }
        }
        wake = wake.into_iter().chain(current.present(elapsed, redraw)?).min();
        if session.browser.is_none() && current.finished() {
            return Ok(());
        }
        let delay = wake.map(|deadline| deadline.saturating_sub(current.start.elapsed()));
        drop(current);
        timer.wait(delay).context("waiting for desktop events")?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Pack;

    #[test]
    fn motion_wakes_once_and_idle_waits_need_no_timer() {
        use windows_sys::Win32::Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT};
        use windows_sys::Win32::System::Threading::WaitForSingleObject;

        FrameTimer(None).wait(Some(Duration::from_millis(1))).unwrap();
        let timer = FrameTimer::new();
        for ms in [0, 250, u32::MAX] {
            assert!(timer.arm(ms).is_none());
        }
        if let Some(handle) = timer.arm(8) {
            assert_eq!(unsafe { WaitForSingleObject(handle, 1000) }, WAIT_OBJECT_0);
            assert_eq!(unsafe { WaitForSingleObject(handle, 32) }, WAIT_TIMEOUT);
        }
    }

    fn with_hidden_world(check: impl FnOnce(&mut World)) {
        static CLASS_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _lock = CLASS_LOCK.lock().unwrap();
        let module = register_sprite_windows().unwrap();
        let mut world = World {
            client: Client::new(Scene::new(Desktop::new([[0, 0, 640, 480]]).unwrap())),
            views: HashMap::new(),
            always_on_top: true,
            shadows: true,
            fullscreen: vec![RECT { left: -100, top: -100, right: 740, bottom: 580 }],
            watch: Watch::new(),
            clock: DisplayClock::default(),
            start: Instant::now(),
        };
        let focus = unsafe { GetFocus() };
        check(&mut world);
        assert_eq!(unsafe { GetFocus() }, focus);
        drop(world);
        unsafe { UnregisterClassW(CLASS, module) };
    }

    #[test]
    fn shadows_follow_visible_pixels_at_the_packs_own_size_and_can_be_removed_at_rest() {
        with_hidden_world(|_| {
            for factor in [1, 2] {
                let mut data: serde_json::Value = serde_json::from_str(include_str!("../examples/wisp.spr")).unwrap();
                data["SPRITE_STATE_DEFAULT"]["sizeMultiplier"] = factor.to_string().into();
                let sprite =
                    sprites::Sprite::from_bytes(data.to_string().as_bytes(), |_| Ok(include_bytes!("../examples/lights.png").to_vec()))
                        .unwrap();
                let sample = || sprite.play(sprites::State::Default).sample(Duration::ZERO).unwrap();
                let image = sample().image;
                assert_eq!(image.dimensions(), (28 * factor, 23 * factor));
                let pos = (30, 50);
                let mut view = View::new(pos, &image, WS_EX_TOPMOST).unwrap();
                // Inspect the backing pixels without committing either window to the desktop.
                view.draw(pos, sample(), &[], false, true, &mut WindowBatch::default()).unwrap();
                let shadow = view.shadow.as_ref().unwrap();
                let style = unsafe { GetWindowLongW(shadow.hwnd, GWL_EXSTYLE) } as u32;
                assert_eq!(style & (WS_EX_TRANSPARENT | WS_EX_NOACTIVATE), WS_EX_TRANSPARENT | WS_EX_NOACTIVATE);
                for (i, pixel) in image.pixels().enumerate() {
                    let [r, g, b, a] = pixel.0;
                    assert_eq!(unsafe { *view.window.bits.add(i) }, [b, g, r, a]);
                    assert_eq!(unsafe { *shadow.bits.add(i) }, [0, 0, 0, a / 4]);
                }
                view.draw(pos, sample(), &[], false, false, &mut WindowBatch::default()).unwrap();
                assert!(view.shadow.is_none());
                view.draw(pos, sample(), &[], false, true, &mut WindowBatch::default()).unwrap();
                assert!(view.shadow.is_some());
            }
        });
    }

    #[test]
    fn a_visitor_has_one_temporary_click_through_layer_even_without_shadows() {
        with_hidden_world(|world| {
            let mut net = sprites::Network::default();
            let from = net.join(Desktop::new([[0, 0, 300, 200]]).unwrap());
            let to = net.join(Desktop::new([[0, 0, 640, 480]]).unwrap());
            let sender = net.scene_mut(from).unwrap();
            let id = sender.add(&Pack::PIP.load().unwrap(), (160, 80), None, None);
            let (body, desktop) = sender.input(id).unwrap();
            body.press((160, 80), Duration::ZERO);
            body.release((200, 80), desktop, Duration::from_millis(40));
            net.advance(Duration::from_millis(200));
            let mut scene = net.leave(to).unwrap();
            let (visitor, pos, sample) = scene.frames().next().unwrap();
            let mut view = View::new(pos, &sample.image, WS_EX_TOPMOST).unwrap();
            // Leave all show requests uncommitted. Inspect the actual layered window and bitmap.
            let mut batch = WindowBatch::default();
            view.draw(pos, sample, &[], false, false, &mut batch).unwrap();
            view.draw_trail(&scene, visitor, &[], &mut batch).unwrap();
            assert!(view.shadow.is_none());
            let layer = view.trail.as_ref().unwrap();
            let style = unsafe { GetWindowLongW(layer.hwnd, GWL_EXSTYLE) } as u32;
            let required = WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_TOPMOST;
            assert_eq!(style & required, required);
            let (_, image) = scene.stardust(visitor).unwrap();
            assert!(image.pixels().any(|p| p[3] > 0));
            for (i, p) in image.pixels().enumerate() {
                let [r, g, b, a] = p.0;
                assert_eq!(unsafe { *layer.bits.add(i) }, [b, g, r, a]);
            }
            let hwnd = layer.hwnd;
            scene.advance(Duration::from_millis(256));
            view.draw_trail(&scene, visitor, &[], &mut batch).unwrap();
            assert_eq!(view.trail.as_ref().unwrap().hwnd, hwnd);

            // The other desktop leaves. A quick throw back now wraps the same window.
            let (body, desktop) = scene.input(visitor).unwrap();
            let (x, y) = body.position();
            body.press((x, y), Duration::from_millis(256));
            body.release((x - 48, y), desktop, Duration::from_millis(296));
            scene.advance_local(Duration::from_millis(416), true);
            let (origin, _) = scene.stardust(visitor).unwrap();
            assert!(origin.0 > 0);
            view.draw_trail(&scene, visitor, &[], &mut batch).unwrap();
            let change = batch.changes.last().unwrap();
            assert_eq!(change.hwnd, hwnd);
            assert_eq!((change.position.x, change.position.y), origin);

            view.draw_trail(&scene, visitor, &world.fullscreen, &mut batch).unwrap();
            assert!(view.trail.is_none());
            view.draw_trail(&scene, visitor, &[], &mut batch).unwrap();
            scene.remove(visitor);
            view.draw_trail(&scene, visitor, &[], &mut batch).unwrap();
            assert!(view.trail.is_none());
        });
    }

    #[test]
    fn an_empty_desktop_waits_for_visitors_without_a_frame_timer() {
        with_hidden_world(|world| {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let local = Endpoint::local(listener.local_addr().unwrap()).unwrap();
            Session::join(&mut world.client, Some(&local)).unwrap();
            assert_eq!(world.present(Duration::ZERO, false).unwrap(), None);
            assert!(!world.finished());
            world.client.disconnect();
            assert!(world.finished());
        });
    }

    #[test]
    fn dismissing_the_last_sprite_ends_an_offline_session() {
        with_hidden_world(|world| {
            let id = world.client.scene.add(&Pack::PIP.load().unwrap(), (510, 80), None, None);
            world.present(Duration::ZERO, false).unwrap();
            assert_eq!(world.views.len(), 1);
            assert!(!world.finished());
            world.client.scene.remove(id);
            assert_eq!(world.present(Duration::ZERO, false).unwrap(), None);
            assert!(world.finished());
        });
    }

    #[test]
    fn moving_hidden_windows_preserves_topmost_visibility_and_focus_for_new_arrivals_too() {
        with_hidden_world(|world| {
            let pack = Pack::PIP.load().unwrap();
            let focus = unsafe { GetFocus() };
            for (index, top) in [true, false, true].into_iter().enumerate() {
                if index > 0 {
                    world.set_always_on_top(top).unwrap();
                }
                world.client.scene.add(&pack, (40 + index as i32 * 70, 30), None, None);
                world.present(Duration::ZERO, false).unwrap();
                assert_eq!(world.views.len(), index + 1);
                let mut batch = WindowBatch::default();
                for view in world.views.values() {
                    let (x, y) = view.position;
                    batch.move_to(view.window.hwnd, POINT { x: x + 10, y: y + index as i32 });
                }
                batch.apply().unwrap();
                for view in world.views.values() {
                    let hwnd = view.window.hwnd;
                    let (x, y) = view.position;
                    let mut rect = RECT::default();
                    assert_ne!(unsafe { GetWindowRect(hwnd, &mut rect) }, 0);
                    assert_eq!((rect.left, rect.top), (x + 10, y + index as i32));
                    assert_eq!(unsafe { IsWindowVisible(hwnd) }, 0);
                    assert_eq!(unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32 & WS_EX_TOPMOST != 0, top);
                }
                assert_eq!(unsafe { GetFocus() }, focus);
            }
        });
    }

    #[test]
    fn group_arrivals_spread_out_before_the_first_physics_step() {
        for (width, height, count) in [(1920, 1080, Scene::MAX_CHARACTERS), (1280, 720, 128), (800, 600, 128), (640, 480, 128)] {
            let desktop = Desktop::new([[-width, -100, 0, height - 100]]).unwrap();
            let work = RECT { left: -width, top: -100, right: 0, bottom: height - 100 };
            let mut scene = Scene::new(desktop);
            let mut arrivals = Arrivals::default();
            arrivals.add(&mut scene, Cast::load(&vec![Pack::PIP; count]).unwrap(), work);
            let mut positions = Vec::<(i32, i32)>::new();
            for (_, (x, y), sample) in scene.frames() {
                let (w, h) = sample.image.dimensions();
                for &(a, b) in &positions {
                    assert!(x.abs_diff(a) >= w || y.abs_diff(b) >= h, "overlapping arrivals on {width}x{height} at {x},{y}");
                }
                positions.push((x, y));
            }
            assert_eq!(positions.len(), count);
        }

        let cast = Cast::load(&vec![Pack::PIP; Scene::MAX_CHARACTERS]).unwrap();
        let tiny = RECT { left: 0, top: 0, right: 320, bottom: 200 };
        let positions = Arrivals::default().positions(&cast, tiny);
        let distinct = positions.iter().collect::<std::collections::HashSet<_>>();
        assert_eq!(distinct.len(), Scene::MAX_CHARACTERS);
        assert!(positions.iter().all(|&(x, y)| (0..=282).contains(&x) && (0..=167).contains(&y)));
    }

    #[test]
    fn a_preview_drop_keeps_its_grab_point_and_leaves_the_launch_sequence_alone() {
        let mut scene = Scene::new(Desktop::new([[0, 0, 800, 600]]).unwrap());
        let work = RECT { left: 0, top: 0, right: 800, bottom: 600 };
        let mut arrivals = Arrivals::default();
        let mut placed = Cast::load(&[Pack::PIP]).unwrap();
        placed.origin = Some((321, 123));
        arrivals.add(&mut scene, placed, work);
        for _ in 0..2 {
            arrivals.add(&mut scene, Cast::load(&[Pack::PIP]).unwrap(), work);
        }
        assert_eq!(scene.frames().map(|(_, pos, _)| pos).collect::<Vec<_>>(), [(321, 123), (32, 117), (86, 117)]);
    }

    #[test]
    fn only_primary_clicks_request_activation() {
        for (cause, expected) in [(WM_LBUTTONDOWN, MA_ACTIVATE), (WM_RBUTTONDOWN, MA_NOACTIVATE), (WM_MOUSEMOVE, MA_NOACTIVATE)] {
            let result = unsafe { window_proc(null_mut(), WM_MOUSEACTIVATE, 0, (cause as isize) << 16) };
            assert_eq!(result, expected as isize);
        }
    }
}
