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
use crate::visits::Visits;
use crate::{Cast, Open, Pack};
use browser::Browser;
use instance::{Inbox, Request};
use keyboard::{FOCUS_CHANGED, Keyboard};
use menu::Command;
use std::cell::RefCell;
use std::collections::{HashMap, hash_map::Entry};
use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};
use surfaces::{Change, Watch, read_desktop};
use tray::Tray;

use anyhow::{Context, Result, ensure};
use image::RgbaImage;
use sprites::{Character, Desktop, Id, Scene, ScreenEdges};
use sprites_relay::{Client, Connection, Endpoint};
use windows_sys::Win32::Foundation::{HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WAIT_FAILED, WPARAM};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::{
    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateWaitableTimerExW, GetCurrentThreadId, SYNCHRONIZATION_SYNCHRONIZE, SetWaitableTimer,
    TIMER_MODIFY_STATE,
};
use windows_sys::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetCapture, GetFocus, ReleaseCapture, SetCapture, VK_LBUTTON, VK_RBUTTON,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::w;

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

impl Window {
    fn new(position: POINT, size: SIZE, extra_style: u32) -> io::Result<Self> {
        let style = WS_EX_LAYERED | WS_EX_TOOLWINDOW | extra_style;
        let mut window = Self {
            hwnd: unsafe {
                CreateWindowExW(
                    style,
                    CLASS,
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

    fn present(&mut self, image: &RgbaImage, position: POINT, opacity: u8) -> Result<()> {
        ensure!(image.dimensions() == (self.size.cx as u32, self.size.cy as u32), "wrong frame dimensions");
        // The top-down 32-bit DIB has one tightly packed BGRA word per pixel.
        // It is selected only in this DC and never accessed from another thread.
        let len = self.size.cx as usize * self.size.cy as usize;
        let pixels = unsafe { std::slice::from_raw_parts_mut(self.bits, len) };
        for (target, pixel) in pixels.iter_mut().zip(image.pixels()) {
            let [r, g, b, a] = pixel.0;
            *target = [b, g, r, a];
        }
        let blend =
            BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: opacity, AlphaFormat: AC_SRC_ALPHA as u8 };
        let ok =
            unsafe { UpdateLayeredWindow(self.hwnd, null_mut(), &position, &self.size, self.dc, &POINT::default(), 0, &blend, ULW_ALPHA) };
        if ok == 0 {
            return Err(io::Error::last_os_error()).context("updating layered window");
        }
        Ok(())
    }

    // Commit position-only changes together without changing focus or Z order.
    fn move_all(moves: &[(HWND, POINT)]) -> Result<()> {
        let flags = SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER;
        if moves.len() > 1 {
            let mut batch = unsafe { BeginDeferWindowPos(moves.len() as i32) };
            for &(hwnd, pos) in moves {
                if batch.is_null() {
                    break;
                }
                batch = unsafe { DeferWindowPos(batch, hwnd, null_mut(), pos.x, pos.y, 0, 0, flags) };
            }
            if !batch.is_null() && unsafe { EndDeferWindowPos(batch) } != 0 {
                return Ok(());
            }
        }
        // A single move needs no batch. Repeat the absolute positions individually
        // if Windows could not allocate or commit a batch.
        for &(hwnd, pos) in moves {
            if unsafe { SetWindowPos(hwnd, null_mut(), pos.x, pos.y, 0, 0, flags) } == 0 {
                return Err(io::Error::last_os_error()).context("moving sprite window");
            }
        }
        Ok(())
    }

    fn set_topmost(&self, enabled: bool) -> io::Result<()> {
        let order = if enabled { HWND_TOPMOST } else { HWND_NOTOPMOST };
        let flags = SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE;
        if unsafe { SetWindowPos(self.hwnd, order, 0, 0, 0, 0, flags) } == 0 {
            return Err(io::Error::last_os_error());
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
    position: (i32, i32),
    last: Option<(Arc<RgbaImage>, u8)>,
}

impl Window {
    fn pointer(&self, character: &mut Character, message: &MSG, desktop: &Desktop, now: Duration) {
        let point = (message.pt.x, message.pt.y);
        if message.message == WM_LBUTTONDOWN {
            unsafe { SetCapture(self.hwnd) };
            character.press(point, now);
        } else if message.message == WM_LBUTTONUP && character.held() {
            character.release(point, desktop, now);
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
        let window = Window::new(POINT { x: position.0, y: position.1 }, size, style).context("creating sprite window")?;
        Ok(Self { window, position, last: None })
    }

    fn preview(&mut self, position: (i32, i32), image: Arc<RgbaImage>) -> Result<()> {
        let movement = self.draw(position, image, 255, &[], false)?;
        Window::move_all(movement.as_slice())
    }

    // Uploading new artwork also sets its position. Only unchanged frames need a move.
    fn draw(
        &mut self,
        (x, y): (i32, i32),
        image: Arc<RgbaImage>,
        opacity: u8,
        fullscreen: &[RECT],
        redraw: bool,
    ) -> Result<Option<(HWND, POINT)>> {
        if fullscreen.iter().any(|r| x < r.right && x + self.window.size.cx > r.left && y < r.bottom && y + self.window.size.cy > r.top) {
            if self.last.take().is_some() {
                self.window.release_pointer();
                unsafe { ShowWindow(self.window.hwnd, SW_HIDE) };
            }
            return Ok(None);
        }
        let moved = self.position != (x, y);
        self.position = (x, y);
        if !redraw && self.last.as_ref().is_some_and(|(previous, alpha)| Arc::ptr_eq(previous, &image) && *alpha == opacity) {
            return Ok(moved.then_some((self.window.hwnd, POINT { x, y })));
        }
        self.window.present(&image, POINT { x, y }, opacity)?;
        if self.last.is_none() {
            unsafe { ShowWindow(self.window.hwnd, SW_SHOWNOACTIVATE) };
        }
        self.last = Some((image, opacity));
        Ok(None)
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
            scene.add(sprite, position, cast.pose, seed);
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

// Display events and the optional session limit still use elapsed time.
// Physics, animation, grabs, effects and visits share the stoppable clock.
#[derive(Default)]
struct Playback {
    stopped: Option<Duration>,
    skipped: Duration,
    visits: Visits,
}

impl Playback {
    fn paused(&self) -> bool {
        self.stopped.is_some()
    }

    fn time(&self, elapsed: Duration) -> Duration {
        self.stopped.unwrap_or(elapsed) - self.skipped
    }

    fn toggle(&mut self, elapsed: Duration) {
        if let Some(start) = self.stopped.take() {
            self.skipped += elapsed - start;
        } else {
            self.stopped = Some(elapsed);
            self.visits.cancel();
        }
    }

    fn visit_due(&mut self, now: Duration, scene: &Scene, fullscreen: &[RECT]) -> bool {
        !self.paused() && self.visits.due(now, fullscreen.is_empty() && scene.can_add(1))
    }

    fn visit_deadline(&self) -> Option<Duration> {
        self.visits.deadline().filter(|_| !self.paused()).map(|time| time + self.skipped)
    }
}

// Windows owns the message loop during a title-bar drag. Both loops advance
// and present the same scene on the same thread and playback clock.
struct World {
    client: Client,
    views: HashMap<Id, View>,
    always_on_top: bool,
    fullscreen: Vec<RECT>,
    watch: Watch,
    playback: Playback,
    start: Instant,
}

impl World {
    fn set_always_on_top(&mut self, enabled: bool) -> Result<()> {
        for view in self.views.values() {
            if let Err(error) = view.window.set_topmost(enabled) {
                for original in self.views.values() {
                    let _ = original.window.set_topmost(self.always_on_top);
                }
                return Err(error).context("Could not change Always on top");
            }
        }
        self.always_on_top = enabled;
        Ok(())
    }

    // Return the character whose menu should open after releasing the scene borrow.
    fn input(&mut self, message: &MSG, keyboard: &mut Keyboard) -> Option<Id> {
        let Self { client, views, playback, start, .. } = self;
        let key = matches!(message.message, WM_KEYDOWN | WM_KEYUP | WM_SYSKEYUP);
        let now = playback.time(start.elapsed());
        if (!playback.paused() && key) || matches!(message.message, FOCUS_CHANGED | WM_LBUTTONDOWN | WM_RBUTTONUP) {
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
                view.window.pointer(body, message, desktop, now);
            }
        }
        None
    }

    // A display change can move a native window without changing the scene's
    // position. Redraw even a paused or single-frame sprite after that snapshot.
    fn advance(&mut self, library: HWND, change: Change, elapsed: Duration) -> bool {
        let Self { client, views, fullscreen, watch, playback, .. } = self;
        let now = playback.time(elapsed);
        let paused = playback.paused();
        let mut redraw = false;
        if let Some((desktop, covered, changed)) = watch.refresh(change, elapsed, || read_desktop(library)) {
            redraw = changed;
            *fullscreen = covered;
            client.advance(now);
            if paused {
                client.scene.relayout_paused(desktop);
            } else {
                client.scene.relayout(desktop);
            }
        }
        let scene = &mut client.scene;
        // A single physical sample drives both the grab and any other characters
        // attracted to it. Normal play never polls the pointer outside a grab.
        let mut point = POINT::default();
        let track = if paused { !unsafe { GetCapture() }.is_null() } else { scene.needs_cursor() };
        let cursor = (track && unsafe { GetCursorPos(&mut point) } != 0).then_some((point.x, point.y));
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
        let Self { client, views, fullscreen, playback, .. } = self;
        let scene = &client.scene;
        let paused = playback.paused();
        let mut wake = client.connection_pending().then_some(elapsed);
        let style = if self.always_on_top { WS_EX_TOPMOST } else { 0 };
        views.retain(|id, _| scene.get(*id).is_some());
        let mut moves = Vec::new();
        for (id, position, sample) in scene.frames() {
            let view = match views.entry(id) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => entry.insert(View::new(position, &sample.image, style)?),
            };
            moves.extend(view.draw(position, sample.image, sample.opacity, fullscreen, redraw)?);
            if (!paused || scene.get(id).is_some_and(Character::held))
                && let Some(remaining) = sample.remaining
            {
                let deadline = elapsed + remaining;
                wake = Some(wake.map_or(deadline, |time| time.min(deadline)));
            }
        }
        Window::move_all(&moves)?;
        Ok(wake)
    }

    fn finished(&self) -> bool {
        self.views.is_empty() && self.client.connection() == Connection::Offline
    }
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
            self.inbox.open(Request::Menu(selection.packs))?;
        }
        if !selection.folders.is_empty() {
            self.add_folders(selection.folders)?;
        }
        Ok(())
    }

    fn command(&mut self, handle: &Rc<RefCell<World>>, command: Command, elapsed: Duration) -> Result<()> {
        let mut world = handle.borrow_mut();
        let World { client, playback, .. } = &mut *world;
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
            Command::SpriteLimit(limit) => {
                scene.set_sprite_limit(limit);
                self.preferences.set_sprite_limit(scene.sprite_limit()).context("Sprite limit applied but could not be saved")?;
            }
            Command::Pause => {
                playback.toggle(elapsed);
            }
            Command::AddPip => self.inbox.open(Request::Menu(vec![Pack::Pip]))?,
            Command::Browse => {
                if self.browser.is_none() {
                    let shared = Rc::clone(handle);
                    self.browser = Some(Browser::new(&self.library, scene.can_add(1), move |hwnd, moved| {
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
                    browser.show();
                }
            }
            Command::CloseBrowser => self.browser = None,
            Command::Explorer => self.tray.explorer()?,
            Command::Open => {
                if let Some(packs) = menu::choose_packs(self.tray.hwnd)? {
                    self.inbox.open(Request::Menu(packs))?;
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
                playback.visits.cancel();
                self.library.forget(id);
                if let Some(browser) = &self.browser {
                    browser.select(&self.library, None)?;
                }
                self.save_folders()?;
            }
            Command::Refresh(id) => {
                playback.visits.cancel();
                self.library.refresh(id)?;
                if let Some(browser) = &self.browser {
                    browser.reload(&self.library)?;
                }
            }
            Command::Visits(seconds) => {
                playback.visits.set(seconds, playback.time(elapsed));
                self.preferences.set_visit_seconds(seconds).context("Visit interval applied but could not be saved")?;
            }
            Command::Invite(pick) => self.inbox.open(Request::Menu(vec![self.library.select(pick)?]))?,
            Command::Place(pick, origin) => self.inbox.open(Request::Place(self.library.select(pick)?, origin))?,
            Command::Quit => unsafe { PostQuitMessage(0) },
        }
        Ok(())
    }

    fn menu(&mut self, handle: &Rc<RefCell<World>>, target: Option<Id>, owner: HWND, point: POINT) {
        let mut world = handle.borrow_mut();
        let World { client, playback, start, .. } = &mut *world;
        let opened = Instant::now();
        let elapsed = opened - *start;
        client.advance(playback.time(elapsed));
        let scene = &mut client.scene;
        if target.is_some_and(|id| scene.get(id).is_none()) {
            return;
        }
        if target.is_none() {
            self.keyboard = Keyboard::default();
            scene.control(None);
        }
        let selection = menu::show(&world, target, owner, point, self.relay.as_ref());
        drop(world);
        if target.is_none() {
            self.tray.dismiss();
        }
        let result = match selection {
            Ok(Some(command)) => self.command(handle, command, elapsed),
            Ok(None) => Ok(()),
            Err(error) => Err(error.into()),
        };
        if let Err(error) = result {
            menu::warn(owner, &error);
        }
        // Exclude the native menu and file picker loops from both timelines.
        handle.borrow_mut().start += opened.elapsed();
    }
}

/// Explorer has no terminal in which to report a failed launch.
pub fn open_files(paths: Vec<PathBuf>) -> Result<()> {
    Open::from_shell(paths).and_then(|open| run(open, None, &[], None, None)).inspect_err(|error| menu::warn(null_mut(), error))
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
pub fn run(
    open: Open,
    duration: Option<Duration>,
    overrides: &[Setting],
    visit_seconds: Option<u32>,
    relay: Option<Endpoint>,
) -> Result<()> {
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
    let mut library = Library::default();
    for path in preferences.folders().filter(|path| sprites_windows::drive(path).is_some()) {
        if let Err(error) = library.add(path.to_owned()) {
            eprintln!("Could not start collection scan: {error}");
        }
    }
    let mut playback = Playback::default();
    playback.visits.set(visit_seconds.unwrap_or_else(|| preferences.visit_seconds()), Duration::ZERO);
    let mut arrivals = Arrivals::default();
    let mut work = work_area()?;
    arrivals.add(&mut scene, first, work);

    let mut client = Client::new(scene);
    let bounce = overrides.iter().rev().find(|s| matches!(s, Setting::Edges(_))) == Some(&Setting::Edges(ScreenEdges::Bounce));
    let online = preferences.online() == Some(true) && !bounce;
    if relay.is_some() || online {
        Session::join(&mut client, relay.as_ref())?;
    }
    let world =
        Rc::new(RefCell::new(World { client, views: HashMap::new(), always_on_top, fullscreen, watch, playback, start: Instant::now() }));
    let mut session = Session { tray, relay, browser: None, info: None, inbox, preferences, library, keyboard: Keyboard::default() };
    let timer = FrameTimer::new();

    loop {
        let mut message = MSG::default();
        while unsafe { PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) } != 0 {
            if message.message == WM_QUIT {
                return Ok(());
            }
            if let Some(point) = session.tray.menu_point(&message) {
                session.menu(&world, None, session.tray.hwnd, point);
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
                let elapsed = opened - world.borrow().start;
                let action = browser.handle(&message, &session.library);
                let modal = matches!(action, Ok(Some(Command::AddFolder)));
                let result = match action {
                    Ok(Some(command)) => session.command(&world, command, elapsed),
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
        let World { client, playback, fullscreen, watch, start, .. } = &mut *current;
        if let Err(error) = client.poll()
            && client.connection() != Connection::Connecting
        {
            session.tray.notice(&format!("Connection stopped. {error}"));
        }
        session.tray.update(playback.paused(), client.connection());
        let scene = &mut client.scene;
        let now = playback.time(elapsed);
        if playback.visit_due(now, scene, fullscreen) {
            let result = session.library.select(Pick::Surprise).and_then(|pack| session.inbox.open(Request::Visit(pack)));
            if let Err(error) = result {
                playback.visits.finish(now);
                eprintln!("Could not invite a visitor: {error}");
            }
        }
        match session.inbox.receive(scene, &mut playback.visits, now) {
            Ok(Some(cast)) => {
                work = work_area().unwrap_or(work);
                arrivals.add(scene, cast, work);
            }
            Ok(None) => {}
            Err(error) => {
                let opened = Instant::now();
                menu::warn(session.tray.hwnd, &error);
                *start += opened.elapsed();
            }
        }
        let mut wake = duration.into_iter().chain(watch.deadline()).chain(playback.visit_deadline()).min();
        if let Some(browser) = &session.browser {
            match browser.update(&session.library, scene.can_add(1), elapsed) {
                Ok(Some(deadline)) => wake = Some(wake.map_or(deadline, |other| other.min(deadline))),
                Ok(None) => {}
                Err(error) => {
                    session.browser = None;
                    menu::warn(session.tray.hwnd, &error);
                }
            }
        }
        wake = wake.into_iter().chain(current.present(elapsed, redraw)?).min();
        if current.finished() {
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
            fullscreen: vec![RECT { left: -100, top: -100, right: 740, bottom: 580 }],
            watch: Watch::new(),
            playback: Playback::default(),
            start: Instant::now(),
        };
        let focus = unsafe { GetFocus() };
        check(&mut world);
        assert_eq!(unsafe { GetFocus() }, focus);
        drop(world);
        unsafe { UnregisterClassW(CLASS, module) };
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
            let id = world.client.scene.add(&Pack::Pip.load().unwrap(), (510, 80), None, None);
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
            let pack = Pack::Pip.load().unwrap();
            let focus = unsafe { GetFocus() };
            for (index, top) in [true, false, true].into_iter().enumerate() {
                if index > 0 {
                    world.set_always_on_top(top).unwrap();
                }
                world.client.scene.add(&pack, (40 + index as i32 * 70, 30), None, None);
                world.present(Duration::ZERO, false).unwrap();
                assert_eq!(world.views.len(), index + 1);
                let moves: Vec<_> = world
                    .views
                    .values()
                    .map(|view| {
                        let (x, y) = view.position;
                        (view.window.hwnd, POINT { x: x + 10, y: y + index as i32 })
                    })
                    .collect();
                Window::move_all(&moves).unwrap();
                for (hwnd, position) in moves {
                    let mut rect = RECT::default();
                    assert_ne!(unsafe { GetWindowRect(hwnd, &mut rect) }, 0);
                    assert_eq!((rect.left, rect.top), (position.x, position.y));
                    assert_eq!(unsafe { IsWindowVisible(hwnd) }, 0);
                    assert_eq!(unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32 & WS_EX_TOPMOST != 0, top);
                }
                assert_eq!(unsafe { GetFocus() }, focus);
            }
        });
    }

    #[test]
    fn group_arrivals_spread_out_before_the_first_physics_step() {
        for (width, height) in [(1280, 720), (800, 600), (640, 480)] {
            let desktop = Desktop::new([[-width, -100, 0, height - 100]]).unwrap();
            let work = RECT { left: -width, top: -100, right: 0, bottom: height - 100 };
            let mut scene = Scene::new(desktop);
            let mut arrivals = Arrivals::default();
            arrivals.add(&mut scene, Cast::load(&vec![Pack::Pip; Scene::MAX_CHARACTERS]).unwrap(), work);
            let mut positions = Vec::<(i32, i32)>::new();
            for (_, (x, y), sample) in scene.frames() {
                let (w, h) = sample.image.dimensions();
                for &(a, b) in &positions {
                    assert!(x.abs_diff(a) >= w || y.abs_diff(b) >= h, "overlapping arrivals on {width}x{height} at {x},{y}");
                }
                positions.push((x, y));
            }
            assert_eq!(positions.len(), Scene::MAX_CHARACTERS);
        }

        let cast = Cast::load(&vec![Pack::Pip; Scene::MAX_CHARACTERS]).unwrap();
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
        let mut placed = Cast::load(&[Pack::Pip]).unwrap();
        placed.origin = Some((321, 123));
        arrivals.add(&mut scene, placed, work);
        for _ in 0..2 {
            arrivals.add(&mut scene, Cast::load(&[Pack::Pip]).unwrap(), work);
        }
        assert_eq!(scene.frames().map(|(_, pos, _)| pos).collect::<Vec<_>>(), [(321, 123), (32, 117), (86, 117)]);
    }

    #[test]
    fn visits_wait_for_playback_and_skip_fullscreen_or_full_scenes() {
        let mut scene = Scene::new(Desktop::new([[0, 0, 800, 600]]).unwrap());
        let id = scene.add(&Pack::Pip.load().unwrap(), (50, 20), None, None);
        let covered = [RECT { left: 0, top: 0, right: 800, bottom: 600 }];
        let mut clock = Playback::default();
        let sec = Duration::from_secs;
        clock.visits.set(10, sec(0));
        clock.toggle(sec(6));
        assert_eq!(clock.visit_deadline(), None);
        assert!(!clock.visit_due(clock.time(sec(100)), &scene, &[]));
        clock.toggle(sec(100));
        assert_eq!(clock.visit_deadline(), Some(sec(104)));
        assert!(!clock.visit_due(clock.time(sec(104)), &scene, &covered));
        assert!(!clock.visit_due(clock.time(sec(105)), &scene, &[]));
        assert!(clock.visit_due(clock.time(sec(114)), &scene, &[]));
        assert!(!clock.visit_due(clock.time(sec(115)), &scene, &covered));
        assert!(!clock.visits.finish(clock.time(sec(115))));
        scene.perform(id, sprites::Action::Duplicate(Scene::MAX_CHARACTERS - 1));
        assert!(!clock.visit_due(clock.time(sec(124)), &scene, &[]));
        scene.remove(id);
        assert!(!clock.visit_due(clock.time(sec(125)), &scene, &[]));
        assert!(clock.visit_due(clock.time(sec(134)), &scene, &[]));
    }

    #[test]
    fn pause_freezes_motion_and_effects_and_resume_never_catches_up() {
        let mut scene = Scene::new(Desktop::new([[0, 0, 800, 600]]).unwrap());
        let pip = Open::default().load().unwrap().sprites.pop().unwrap();
        let falling = scene.add(&pip, (50, 20), None, None);
        let leaving = scene.add(&pip, (400, 400), None, None);
        scene.destroy(leaving);
        let mut playback = Playback::default();
        let ms = Duration::from_millis;
        scene.advance(playback.time(ms(80)));
        let before = scene.get(falling).unwrap().position();
        let opacity = scene.frames().find(|(id, _, _)| *id == leaving).unwrap().2.opacity;
        playback.toggle(ms(80));
        scene.advance(playback.time(ms(10_000)));
        let added = scene.add(&pip, (200, 10), None, None);
        scene.advance(playback.time(ms(20_000)));
        assert_eq!(scene.get(falling).unwrap().position(), before);
        assert_eq!(scene.get(added).unwrap().position(), (200, 10));
        assert_eq!(scene.frames().find(|(id, _, _)| *id == leaving).unwrap().2.opacity, opacity);
        playback.toggle(ms(20_000));
        scene.advance(playback.time(ms(20_016)));
        let dy = scene.get(falling).unwrap().position().1 - before.1;
        assert!((1..6).contains(&dy));
        assert!(scene.get(leaving).is_some());
        playback.toggle(ms(20_016));
        playback.toggle(ms(32_016));
        assert_eq!(playback.time(ms(32_016)), ms(96));
    }

    #[test]
    fn only_primary_clicks_request_activation() {
        for (cause, expected) in [(WM_LBUTTONDOWN, MA_ACTIVATE), (WM_RBUTTONDOWN, MA_NOACTIVATE), (WM_MOUSEMOVE, MA_NOACTIVATE)] {
            let result = unsafe { window_proc(null_mut(), WM_MOUSEACTIVATE, 0, (cause as isize) << 16) };
            assert_eq!(result, expected as isize);
        }
    }
}
