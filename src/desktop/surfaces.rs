//! Translate native geometry to one immutable desktop snapshot. No window text or pixels are read.

use std::cell::Cell;
use std::io;
use std::ptr::{null, null_mut};
use std::time::Duration;

use anyhow::{Context, Result};
use sprites::{Desktop, Window};
use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT};
use windows_sys::Win32::Graphics::{Dwm::*, Gdi::*};
use windows_sys::Win32::UI::{Accessibility::*, WindowsAndMessaging::*};

// A native menu or sizing loop can consume our wakeup before the scene sees it.
// Keep the strongest outstanding change on the desktop thread until it is handled.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Change {
    #[default]
    None,
    Windows,
    Displays,
    Resume,
}

thread_local! {
    static PENDING: Cell<Change> = const { Cell::new(Change::None) };
}

impl Change {
    pub(super) fn request(self) {
        let previous = PENDING.get();
        PENDING.set(previous.max(self));
        if previous == Self::None {
            unsafe { PostMessageW(null_mut(), WM_NULL, 0, 0) };
        }
    }

    pub(super) fn take() -> Self {
        PENDING.take()
    }
}

fn application_window(hwnd: HWND, library: HWND) -> bool {
    let mut owner = 0;
    unsafe { GetWindowThreadProcessId(hwnd, &mut owner) };
    if owner == std::process::id() && hwnd != library {
        return false;
    }
    let style = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32;
    style & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT) == 0
}

fn geometry(hwnd: HWND, library: HWND) -> Option<Window> {
    let mut hidden = 0u32;
    let mut rect = RECT::default();
    unsafe {
        if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 || hwnd == GetShellWindow() || !application_window(hwnd, library) {
            return None;
        }
        DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED as u32, (&raw mut hidden).cast(), size_of::<u32>() as u32);
        if hidden != 0 {
            return None;
        }
        if DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS as u32, (&raw mut rect).cast(), size_of::<RECT>() as u32) < 0
            && GetWindowRect(hwnd, &mut rect) == 0
        {
            return None;
        }
    }
    if rect.left >= rect.right || rect.top >= rect.bottom {
        return None;
    }
    Some(Window { id: hwnd as usize, bounds: [rect.left, rect.top, rect.right, rect.bottom], solid: unsafe { IsZoomed(hwnd) == 0 } })
}

fn covers([l, t, r, b]: [i32; 4], screen: &RECT) -> bool {
    l <= screen.left && t <= screen.top && r >= screen.right && b >= screen.bottom
}

fn desktop(displays: &[MONITORINFO]) -> Result<Desktop> {
    Desktop::from_displays(displays.iter().map(|display| {
        let r = display.rcWork;
        ([r.left, r.top, r.right, display.rcMonitor.bottom], r.bottom)
    }))
}

pub(super) fn read_desktop(library: HWND) -> Result<(Desktop, Vec<RECT>)> {
    unsafe extern "system" fn collect(monitor: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> i32 {
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        if unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 {
            // A partial snapshot could strand the whole cast on the wrong monitor.
            return 0;
        }
        // EnumDisplayMonitors invokes this callback synchronously on the calling thread.
        let displays = unsafe { &mut *(data as *mut Vec<MONITORINFO>) };
        displays.push(info);
        1
    }
    let mut displays = Vec::<MONITORINFO>::new();
    if unsafe { EnumDisplayMonitors(null_mut(), null(), Some(collect), (&raw mut displays) as LPARAM) } == 0 {
        return Err(io::Error::last_os_error()).context("enumerating monitors");
    }
    struct Snapshot {
        library: HWND,
        windows: Vec<Window>,
    }
    unsafe extern "system" fn collect_window(hwnd: HWND, data: LPARAM) -> i32 {
        // Keep the library in its actual front-to-back position for edge clipping.
        let snapshot = unsafe { &mut *(data as *mut Snapshot) };
        if let Some(window) = geometry(hwnd, snapshot.library) {
            snapshot.windows.push(window);
        }
        1
    }
    let mut snapshot = Snapshot { library, windows: Vec::new() };
    if unsafe { EnumWindows(Some(collect_window), (&raw mut snapshot) as LPARAM) } == 0 {
        return Err(io::Error::last_os_error()).context("enumerating desktop windows");
    }
    let windows = snapshot.windows;
    let foreground = unsafe { GetForegroundWindow() };
    let mut fullscreen = Vec::new();
    if let Some(active) = windows.iter().find(|w| w.id == foreground as usize)
        && unsafe { GetWindowLongW(foreground, GWL_STYLE) as u32 } & WS_CAPTION != WS_CAPTION
    {
        for display in &displays {
            if covers(active.bounds, &display.rcMonitor) {
                fullscreen.push(display.rcMonitor);
            }
        }
    }
    Ok((desktop(&displays)?.with_windows(windows), fullscreen))
}

// Out-of-context callbacks run on the message thread. Never enumerate other windows
// in a callback, which can re-enter the message loop.
unsafe extern "system" fn invalidate(_: HWINEVENTHOOK, event: u32, hwnd: HWND, object: i32, _: i32, _: u32, _: u32) {
    if event == EVENT_SYSTEM_FOREGROUND
        || (object == OBJID_WINDOW && !hwnd.is_null() && unsafe { GetWindowLongW(hwnd, GWL_STYLE) as u32 } & WS_CHILD == 0)
    {
        Change::Windows.request();
    }
}

pub(super) struct Watch {
    hooks: Vec<HWINEVENTHOOK>,
    pending: Change,
    next: Duration,
    fallback: bool,
}

impl Watch {
    pub(super) fn new() -> Self {
        let ranges = [
            (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
            (EVENT_OBJECT_DESTROY, EVENT_OBJECT_REORDER),
            (EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE),
            (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
            (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
        ];
        let hooks: Vec<_> = ranges
            .iter()
            .filter_map(|&(start, end)| {
                let hook = unsafe {
                    SetWinEventHook(start, end, null_mut(), Some(invalidate), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS)
                };
                (!hook.is_null()).then_some(hook)
            })
            .collect();
        Self { fallback: hooks.len() != ranges.len(), hooks, pending: Change::None, next: Duration::ZERO }
    }

    pub(super) fn refresh(
        &mut self,
        change: Change,
        now: Duration,
        read: impl FnOnce() -> Result<(Desktop, Vec<RECT>)>,
    ) -> Option<(Desktop, Vec<RECT>, bool)> {
        self.pending = self.pending.max(change);
        if self.deadline().is_none_or(|time| time > now) {
            return None;
        }
        // During a display transition Windows can briefly report no usable work area.
        // Keep the last good snapshot and retry even if no further event arrives.
        let Ok((desktop, covered)) = read() else {
            self.next = now + Duration::from_millis(250);
            self.pending = Change::Displays;
            return None;
        };
        self.next = now + Duration::from_millis(if self.fallback { 150 } else { 16 });
        let redraw = std::mem::take(&mut self.pending) >= Change::Displays;
        Some((desktop, covered, redraw))
    }

    pub(super) fn deadline(&self) -> Option<Duration> {
        (self.pending != Change::None || self.fallback).then_some(self.next)
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        for hook in &self.hooks {
            unsafe { UnhookWinEvent(*hook) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_display_retries_without_another_notification_and_redraws_once() {
        let mut watch = Watch { hooks: Vec::new(), pending: Change::None, next: Duration::ZERO, fallback: false };
        let read = || Ok((Desktop::new([[0, 0, 800, 600]])?, Vec::new()));
        let ms = Duration::from_millis;
        let (_, _, redraw) = watch.refresh(Change::Windows, ms(0), read).unwrap();
        assert!(!redraw);
        assert!(watch.refresh(Change::Displays, ms(1), read).is_none());
        let missing = || Ok((Desktop::new([])?, Vec::new()));
        assert!(watch.refresh(Change::Windows, ms(16), missing).is_none());
        let retry = watch.deadline().unwrap();
        assert!(retry > ms(16) && retry < ms(1000));
        assert!(watch.refresh(Change::None, retry - ms(1), read).is_none());
        let (_, _, redraw) = watch.refresh(Change::None, retry, read).unwrap();
        assert!(redraw);
        assert_eq!(watch.deadline(), None);
        assert!(watch.refresh(Change::None, ms(1000), read).is_none());
    }

    #[test]
    fn only_the_open_library_can_contribute_a_surface_from_our_process() {
        use super::super::Browser;
        use crate::collection::Library;

        let library = Browser::new(&Library::default(), Default::default(), |_, _| Ok(())).unwrap();
        let other = Browser::new(&Library::default(), Default::default(), |_, _| Ok(())).unwrap();
        assert!(application_window(library.hwnd, library.hwnd));
        assert!(!application_window(other.hwnd, library.hwnd));
        assert!(!application_window(library.hwnd, null_mut()));
        assert!(geometry(library.hwnd, library.hwnd).is_none(), "hidden windows have no edges");
    }

    #[test]
    fn a_taskbar_at_a_shared_seam_does_not_create_a_network_exit() {
        use sprites::{Gravity, Original, Scene, ScreenEdges};
        let display = |left, top| {
            let rc = RECT { left, top, right: left + 640, bottom: top + 480 };
            MONITORINFO { rcMonitor: rc, rcWork: RECT { bottom: rc.bottom - 48, ..rc }, ..Default::default() }
        };
        let mut scene = Scene::new(desktop(&[display(0, -480), display(320, 0)]).unwrap());
        scene.set_screen_edges(ScreenEdges::WrapSides);
        scene.set_gravity(Gravity::Off);
        scene.advance_local(Duration::ZERO, true);
        let pip = Original::Pip.load().unwrap();
        for (x, t) in [(120, 0), (420, 96)] {
            let id = scene.add(&pip, (x, -100), None, None);
            let (body, desktop) = scene.input(id).unwrap();
            body.press((x, -100), Duration::from_millis(t));
            body.release((x, -16), desktop, Duration::from_millis(t + 48));
            scene.advance_local(Duration::from_millis(t + 96), true);
            assert_eq!(scene.stardust(id).is_some(), x == 120);
            if x == 420 {
                assert!(scene.get(id).unwrap().position().1 > 0);
            }
            scene.remove(id);
        }
    }

    #[test]
    fn full_screen_coverage_excludes_windows_that_end_at_the_taskbar() {
        let monitor = RECT { left: -1920, top: -90, right: 0, bottom: 990 };
        assert!(covers([-1920, -90, 0, 990], &monitor));
        assert!(!covers([-1920, -90, 0, 942], &monitor));
        assert!(!covers([0, 0, 1920, 1080], &monitor));
    }
}
