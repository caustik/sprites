//! One message-only receiver per interactive desktop. Decode on its thread,
//! then hand a complete cast to the scene between simulation steps.

use std::cell::OnceCell;
use std::ffi::OsString;
use std::io;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use sprites::Scene;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WAIT_ABANDONED, WAIT_OBJECT_0, WPARAM};
use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::{CreateMutexW, GetCurrentThreadId, ReleaseMutex, WaitForSingleObject};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::w;

use crate::visits::Visits;
use crate::{Cast, Open, Pack};

// Native tests must never discover or receive requests from a live desktop session.
const CLASS: *const u16 = if cfg!(test) { w!("Sprites.Tests.Open") } else { w!("Sprites.Open") };
const TAG: usize = u32::from_le_bytes(*b"SPR1") as usize;
const MAX_WORDS: usize = 65536;
const WAKE: u32 = WM_APP + 3;
const ACCEPTED: LRESULT = 1;
const FULL: LRESULT = 2;
const BUSY: LRESULT = 3;

impl Open {
    // Treat the whole selection as filenames, even on the very first launch.
    pub(super) fn from_shell(paths: Vec<PathBuf>) -> Result<Self> {
        ensure!((1..=Scene::MAX_CHARACTERS).contains(&paths.len()), "Choose between 1 and {} files", Scene::MAX_CHARACTERS);
        for path in &paths {
            ensure!(sprites_windows::supported(path) && sprites_windows::inspect(path)?.is_file(), "Choose a local .spr or .spi file");
        }
        Ok(Self { paths, ..Self::default() })
    }

    // Native UTF-16 preserves paths even when they cannot be represented in
    // UTF-8. Only arrival options cross this boundary. Never forward a command line.
    fn encode(&self) -> Result<Vec<u16>> {
        let mut words = vec![u16::from(self.demo) | (u16::from(self.no_roam) << 1)];
        words.extend(self.pose.as_deref().unwrap_or_default().encode_utf16());
        words.push(0);
        for path in &self.paths {
            let path = std::path::absolute(path)?;
            words.extend(path.as_os_str().encode_wide());
            words.push(0);
            ensure!(words.len() <= MAX_WORDS, "launch request too long");
        }
        Ok(words)
    }

    fn decode(words: &[u16]) -> Result<Self> {
        ensure!((2..=MAX_WORDS).contains(&words.len()) && words.last() == Some(&0), "invalid launch request");
        let flags = words[0];
        ensure!(flags <= 3, "unknown launch options");
        let mut fields = words[1..words.len() - 1].split(|&word| word == 0);
        let pose = fields.next().unwrap();
        let pose = (!pose.is_empty()).then(|| String::from_utf16(pose)).transpose()?;
        let mut paths = Vec::new();
        for field in fields {
            let path = PathBuf::from(OsString::from_wide(field));
            Self::check_path(&path)?;
            paths.push(path);
            ensure!(paths.len() <= Scene::MAX_CHARACTERS, "too many packs in one launch");
        }
        Ok(Self { paths, pose, demo: flags & 1 != 0, no_roam: flags & 2 != 0 })
    }

    fn check_path(path: &Path) -> Result<()> {
        ensure!(sprites_windows::local(path) && sprites_windows::supported(path), "Choose a local .spr or .spi file");
        Ok(())
    }

    fn forward(&self, owner: HWND) -> Result<()> {
        let words = self.encode()?;
        let data = COPYDATASTRUCT { dwData: TAG, cbData: (words.len() * 2) as u32, lpData: words.as_ptr().cast_mut().cast() };
        let mut result = 0;
        let flags = SMTO_BLOCK | SMTO_ERRORONEXIT;
        if unsafe { SendMessageTimeoutW(owner, WM_COPYDATA, 0, (&raw const data) as isize, flags, 10_000, &mut result) } == 0 {
            return Err(io::Error::last_os_error()).context("the running Sprites session did not answer");
        }
        match result as LRESULT {
            ACCEPTED => Ok(()),
            FULL => bail!("The new sprites would exceed the sprite limit. Check Sprite limit in the tray menu."),
            BUSY => bail!("the running Sprites session is busy or closing"),
            _ => bail!("Sprites could not open the requested packs or pose"),
        }
    }
}

// Serialize discovery and publication, including two simultaneous first launches.
// The lock is released before a secondary process waits for an answer.
struct Startup(OwnedHandle);

impl Startup {
    fn lock() -> Result<Self> {
        let mutex = unsafe { CreateMutexW(null(), 0, w!("Local\\Sprites.Startup")) };
        if mutex.is_null() {
            return Err(io::Error::last_os_error()).context("creating startup mutex");
        }
        let handle = unsafe { OwnedHandle::from_raw_handle(mutex) };
        match unsafe { WaitForSingleObject(mutex, 10_000) } {
            WAIT_OBJECT_0 | WAIT_ABANDONED => Ok(Self(handle)),
            _ => bail!("could not acquire the Sprites startup lock"),
        }
    }
}

impl Drop for Startup {
    fn drop(&mut self) {
        unsafe { ReleaseMutex(self.0.as_raw_handle()) };
    }
}

pub(super) enum Request {
    Menu(Vec<Pack>),
    Place(Pack, (i32, i32)),
    Visit(Pack),
}

impl Request {
    fn packs(&self) -> &[Pack] {
        match self {
            Self::Menu(packs) => packs,
            Self::Place(pack, _) | Self::Visit(pack) => std::slice::from_ref(pack),
        }
    }

    fn load(self) -> Pending {
        let result = Cast::load(self.packs());
        match self {
            Self::Menu(_) => Pending::Menu(result),
            Self::Place(_, origin) => Pending::Menu(result.map(|cast| Cast { origin: Some(origin), ..cast })),
            Self::Visit(_) => Pending::Visit(result),
        }
    }
}

enum Pending {
    Launch(Cast, SyncSender<LRESULT>),
    Menu(Result<Cast>),
    Visit(Result<Cast>),
}

impl Cast {
    pub(super) fn check_room(&self, scene: &Scene) -> Result<()> {
        ensure!(
            scene.can_add(self.sprites.len()),
            "This group would exceed the sprite limit ({}). Choose fewer packs or check Sprite limit in the tray menu.",
            scene.sprite_limit()
        );
        Ok(())
    }
}

impl Pending {
    fn accept(self, scene: &Scene, visits: &mut Visits, now: Duration) -> Result<Option<Cast>> {
        let (cast, reply) = match self {
            Self::Launch(cast, reply) => (cast, Some(reply)),
            Self::Menu(result) => (result?, None),
            Self::Visit(result) => {
                // A moved or broken pack must never interrupt the desktop with a dialog.
                if !visits.finish(now) || !scene.can_add(1) || scene.frames().next().is_none() {
                    return Ok(None);
                }
                return Ok(result.inspect_err(|e| eprintln!("Could not load visitor: {e:#}")).ok());
            }
        };
        if let Some(reply) = reply {
            // If the sender timed out while a menu was open, discard the request.
            let fits = scene.can_add(cast.sprites.len());
            let delivered = reply.send(if fits { ACCEPTED } else { FULL }).is_ok();
            return Ok((delivered && fits).then_some(cast));
        }
        cast.check_room(scene)?;
        Ok(Some(cast))
    }
}

struct Loader {
    ui: u32,
    requests: SyncSender<Pending>,
}

thread_local! {
    static LOADER: OnceCell<Loader> = const { OnceCell::new() };
}

impl Loader {
    fn open(&self, words: &[u16]) -> Result<LRESULT> {
        let cast = Open::decode(words)?.load()?;
        let (reply, answer) = mpsc::sync_channel(0);
        if self.requests.try_send(Pending::Launch(cast, reply)).is_err() || unsafe { PostThreadMessageW(self.ui, WAKE, 0, 0) } == 0 {
            return Ok(BUSY);
        }
        Ok(answer.recv_timeout(Duration::from_secs(4)).unwrap_or(BUSY))
    }

    fn listen(self, menu: Receiver<Request>, ready: SyncSender<io::Result<u32>>) {
        let module = unsafe { GetModuleHandleW(null()) };
        let class = WNDCLASSW { lpfnWndProc: Some(receive), hInstance: module, lpszClassName: CLASS, ..Default::default() };
        LOADER.with(|slot| {
            let _ = slot.set(self);
        });
        let window = unsafe {
            if RegisterClassW(&class) == 0 {
                let _ = ready.send(Err(io::Error::last_os_error()));
                return;
            }
            CreateWindowExW(0, CLASS, null(), 0, 0, 0, 0, 0, HWND_MESSAGE, null_mut(), module, null())
        };
        if window.is_null() {
            let _ = ready.send(Err(io::Error::last_os_error()));
            return;
        }
        if ready.send(Ok(unsafe { GetCurrentThreadId() })).is_ok() {
            LOADER.with(|slot| slot.get().unwrap().pump(menu));
        }
        unsafe { DestroyWindow(window) };
    }

    fn pump(&self, menu: Receiver<Request>) {
        let mut message = MSG::default();
        while unsafe { GetMessageW(&mut message, null_mut(), 0, 0) } > 0 {
            if message.message == WAKE && message.hwnd.is_null() {
                if let Ok(request) = menu.try_recv()
                    && self.requests.send(request.load()).is_ok()
                {
                    unsafe { PostThreadMessageW(self.ui, WAKE, 0, 0) };
                }
            } else {
                unsafe { DispatchMessageW(&message) };
            }
        }
    }
}

unsafe extern "system" fn receive(hwnd: HWND, message: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if message == WM_CLOSE {
        return 0;
    }
    if message != WM_COPYDATA {
        return unsafe { DefWindowProcW(hwnd, message, wp, lp) };
    }
    // Windows marshals WM_COPYDATA and owns the buffer only during this call.
    let Some(data) = (unsafe { (lp as *const COPYDATASTRUCT).as_ref() }) else { return 0 };
    let len = data.cbData as usize;
    let words = data.lpData.cast::<u16>();
    if data.dwData != TAG || len > MAX_WORDS * 2 || !len.is_multiple_of(2) || words.is_null() || !words.is_aligned() {
        return 0;
    }
    let words = unsafe { std::slice::from_raw_parts(words, len / 2) };
    LOADER.with(|slot| match slot.get().unwrap().open(words) {
        Ok(reply) => reply,
        Err(error) => {
            eprintln!("Could not add sprites: {error:#}");
            0
        }
    })
}

pub(super) struct Inbox {
    requests: Receiver<Pending>,
    menu: SyncSender<Request>,
    thread: u32,
}

impl Inbox {
    pub(super) fn start(open: Open, require_new: bool) -> Result<Option<(Self, Cast)>> {
        let startup = Startup::lock()?;
        let owner = unsafe { FindWindowExW(HWND_MESSAGE, null_mut(), CLASS, null()) };
        if !owner.is_null() {
            ensure!(!require_new, "Sprites is already running on this desktop. Exit Sprites before starting it with --relay.");
            drop(startup);
            open.forward(owner)?;
            return Ok(None);
        }
        let first = open.load()?;
        // Make the UI thread's queue available before advertising the receiver.
        unsafe { PeekMessageW(&mut MSG::default(), null_mut(), 0, 0, PM_NOREMOVE) };
        let (send, requests) = mpsc::sync_channel(1);
        let loader = Loader { ui: unsafe { GetCurrentThreadId() }, requests: send };
        let (ready, started) = mpsc::sync_channel(0);
        let (menu, picks) = mpsc::sync_channel(1);
        thread::Builder::new().name("pack loader".into()).spawn(move || loader.listen(picks, ready))?;
        let thread = started.recv()?.context("creating the pack receiver")?;
        Ok(Some((Self { requests, menu, thread }, first)))
    }

    pub(super) fn open(&self, request: Request) -> Result<()> {
        for pack in request.packs() {
            if let Pack::File(path) | Pack::Collected(path, _) = pack {
                Open::check_path(path)?;
            }
        }
        ensure!(self.menu.try_send(request).is_ok(), "The pack loader is busy");
        ensure!(unsafe { PostThreadMessageW(self.thread, WAKE, 0, 0) } != 0, "Could not wake the pack loader");
        Ok(())
    }

    pub(super) fn receive(&self, scene: &Scene, visits: &mut Visits, now: Duration) -> Result<Option<Cast>> {
        match self.requests.try_recv() {
            Ok(pending) => pending.accept(scene, visits, now),
            Err(_) => Ok(None),
        }
    }
}

impl Drop for Inbox {
    fn drop(&mut self) {
        unsafe { PostThreadMessageW(self.thread, WM_QUIT, 0, 0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sprites::{Desktop, Facing, Gravity, ScreenEdges, State};
    use std::sync::{Arc, Barrier};
    use std::time::Instant;

    #[test]
    fn explorer_opens_the_same_group_on_first_and_later_launches() {
        let dir = tempfile::tempdir().unwrap();
        let pip = dir.path().join("Pip & friends 🦊.SPR");
        std::fs::copy("examples/pip.spr", &pip).unwrap();
        for asset in ["pip.png", "wish.spi", "lights.png"] {
            std::fs::copy(Path::new("examples").join(asset), dir.path().join(asset)).unwrap();
        }
        let wish = dir.path().join("wish.spi");
        let first = Open::from_shell(vec![pip.clone(), wish.clone()]).unwrap();
        let later = Open::decode(&first.encode().unwrap()).unwrap();
        assert_eq!(later.paths, [pip, wish]);
        assert_eq!(first.load().unwrap().sprites.len(), 2);
        assert_eq!(later.load().unwrap().sprites.len(), 2);
    }

    #[test]
    fn explorer_rejects_options_and_invalid_selections_before_starting_a_session() {
        let pip = std::path::absolute("examples/pip.spr").unwrap();
        assert!(Open::from_shell(vec![]).is_err());
        assert!(Open::from_shell(vec![pip.clone(); Scene::MAX_CHARACTERS + 1]).is_err());
        for invalid in ["--demo", "examples/pip.spr", r"\\host\share\pack.spi", r"C:\missing.txt"] {
            assert!(Open::from_shell(vec![pip.clone(), invalid.into()]).is_err());
        }
        assert!(Open::from_shell(vec![pip.clone(), pip.with_extension("png")]).is_err());
    }

    #[test]
    fn forwards_native_absolute_paths_and_arrival_options_only() {
        let paths = vec![PathBuf::from("examples/pip.spr"), PathBuf::from("two words/🦊 狐.SPI")];
        let open = Open { paths: paths.clone(), pose: Some("walk-left".into()), no_roam: true, demo: false };
        let request = Open::decode(&open.encode().unwrap()).unwrap();
        assert_eq!(request.paths, paths.iter().map(|p| std::path::absolute(p).unwrap()).collect::<Vec<_>>());
        assert_eq!(request.pose, open.pose);
        assert!(request.no_roam);
        let demo = Open { demo: true, ..Default::default() };
        assert_eq!(Open::decode(&demo.encode().unwrap()).unwrap().load().unwrap().sprites.len(), 4);
    }

    #[test]
    fn rejects_partial_messages_unknown_options_and_nonlocal_paths() {
        for words in [&[][..], &[0], &[4, 0], &[0, 1], &[0, 0, 0], &[0, 0xd800, 0], &vec![0; MAX_WORDS + 1]] {
            assert!(Open::decode(words).is_err());
        }
        for path in [r"relative.spr", r"C:relative.spr", r"\\host\share\file.spi", r"\\.\drive\file.spr", r"C:\other.txt"] {
            let mut words = vec![0, 0];
            words.extend(path.encode_utf16());
            words.push(0);
            assert!(Open::decode(&words).is_err(), "{path}");
        }
    }

    #[test]
    fn a_drop_preserves_its_position_without_moving_the_next_invitation() {
        let mut scene = Scene::new(Desktop::new([[0, 0, 640, 480]]).unwrap());
        let mut visits = Visits::default();
        let mut arrivals = super::super::Arrivals::default();
        let area = windows_sys::Win32::Foundation::RECT { left: 0, top: 0, right: 640, bottom: 480 };
        let position = (417, 256);
        for request in [Request::Place(Pack::Pip, position), Request::Menu(vec![Pack::Pip])] {
            let cast = request.load().accept(&scene, &mut visits, Duration::ZERO).unwrap().unwrap();
            arrivals.add(&mut scene, cast, area);
        }
        let positions = scene.frames().map(|(_, position, _)| position).collect::<Vec<_>>();
        assert_eq!(positions.len(), 2);
        assert_eq!(positions[0], position);
        assert_eq!(positions[1].0, 32);
    }

    #[test]
    fn first_launch_forwarded_groups_and_pending_invitations_share_the_selected_limit() {
        let mut scene = Scene::new(Desktop::new([[0, 0, 640, 480]]).unwrap());
        let mut visits = Visits::default();
        let cast = Open { demo: true, ..Default::default() }.load().unwrap();
        scene.set_sprite_limit(3);
        assert!(cast.check_room(&scene).is_err());
        scene.set_sprite_limit(4);
        cast.check_room(&scene).unwrap();
        scene.add(&cast.sprites[0], (30, 50), None, None);
        let (reply, answer) = mpsc::sync_channel(1);
        assert!(Pending::Launch(cast, reply).accept(&scene, &mut visits, Duration::ZERO).unwrap().is_none());
        assert_eq!(answer.try_recv().unwrap(), FULL);
        visits.set(10, Duration::ZERO);
        let now = Duration::from_secs(10);
        assert!(visits.due(now, true));
        let visit = Request::Visit(Pack::Pip).load();
        let drop = Request::Place(Pack::Pip, (12, 34)).load();
        scene.set_sprite_limit(1);
        assert!(visit.accept(&scene, &mut visits, now).unwrap().is_none());
        assert!(drop.accept(&scene, &mut visits, now).is_err());
        assert_eq!(scene.frames().count(), 1);
    }

    #[test]
    fn full_and_abandoned_requests_never_add_a_partial_cast() {
        let mut scene = Scene::new(Desktop::new([[0, 0, 640, 480]]).unwrap());
        let mut visits = Visits::default();
        let cast = Open::default().load().unwrap();
        let (reply, cancelled) = mpsc::sync_channel(0);
        drop(cancelled);
        assert!(Pending::Launch(cast, reply).accept(&scene, &mut visits, Duration::ZERO).unwrap().is_none());

        let cast = Open { demo: true, ..Default::default() }.load().unwrap();
        let first = scene.add(&cast.sprites[0], (30, 50), None, None);
        scene.perform(first, sprites::Action::Duplicate(Scene::MAX_CHARACTERS - 2));
        assert!(scene.can_add(1));
        let (reply, answer) = mpsc::sync_channel(1);
        assert!(Pending::Launch(cast, reply).accept(&scene, &mut visits, Duration::ZERO).unwrap().is_none());
        assert_eq!(answer.try_recv().unwrap(), FULL);
        let group = Open { demo: true, ..Default::default() };
        assert!(Pending::Menu(group.load()).accept(&scene, &mut visits, Duration::ZERO).is_err());
        assert_eq!(scene.frames().count(), Scene::MAX_CHARACTERS - 1);
    }

    #[test]
    fn a_visitor_cannot_interrupt_with_an_error_or_restart_an_empty_scene() {
        let mut scene = Scene::new(Desktop::new([[0, 0, 640, 480]]).unwrap());
        let id = scene.add(&Pack::Pip.load().unwrap(), (10, 20), None, None);
        let mut visits = Visits::default();
        let sec = Duration::from_secs;
        visits.set(10, sec(0));
        assert!(visits.due(sec(10), true));
        let missing = Pending::Visit(Err(io::Error::from(io::ErrorKind::NotFound).into()));
        assert!(missing.accept(&scene, &mut visits, sec(10)).unwrap().is_none());
        assert!(visits.due(sec(20), true));
        let guest = Pending::Visit(Cast::load(&[Pack::Wisp]));
        assert!(guest.accept(&scene, &mut visits, sec(20)).unwrap().is_some());
        assert!(visits.due(sec(30), true));
        scene.remove(id);
        let late = Pending::Visit(Cast::load(&[Pack::Wisp]));
        assert!(late.accept(&scene, &mut visits, sec(30)).unwrap().is_none());
    }

    #[test]
    fn simultaneous_launches_elect_one_owner_and_share_one_scene() {
        let start = Arc::new(Barrier::new(4));
        let launches = (0..4)
            .map(|_| {
                let start = start.clone();
                thread::spawn(move || {
                    start.wait();
                    let open = Open { pose: Some("walk-left".into()), no_roam: true, ..Default::default() };
                    let Some((inbox, first)) = Inbox::start(open, false).unwrap() else { return false };
                    assert!(Inbox::start(Open::default(), true).is_err());
                    let mut scene = Scene::new(Desktop::new([[0, 0, 640, 480]]).unwrap());
                    scene.set_gravity(Gravity::Off);
                    scene.set_screen_edges(ScreenEdges::WrapSides);
                    let mut arrivals = super::super::Arrivals::default();
                    let area = windows_sys::Win32::Foundation::RECT { left: 0, top: 0, right: 640, bottom: 480 };
                    arrivals.add(&mut scene, first, area);
                    let deadline = Instant::now() + Duration::from_secs(6);
                    let mut visits = Visits::default();
                    while scene.frames().count() < 4 && Instant::now() < deadline {
                        if let Some(cast) = inbox.receive(&scene, &mut visits, Duration::ZERO).unwrap() {
                            arrivals.add(&mut scene, cast, area);
                        }
                        thread::sleep(Duration::from_millis(2));
                    }
                    assert_eq!(scene.gravity(), Gravity::Off);
                    assert_eq!(scene.screen_edges(), ScreenEdges::WrapSides);
                    let mut xs = Vec::new();
                    for (id, (x, _), _) in scene.frames() {
                        assert_eq!(scene.get(id).unwrap().pose(), State::Walk(Facing::Left));
                        xs.push(x);
                    }
                    assert_eq!(xs.len(), 4);
                    assert!(xs.windows(2).all(|p| p[0] < p[1]));
                    true
                })
            })
            .collect::<Vec<_>>();
        let owners = launches.into_iter().map(|launch| launch.join().unwrap()).filter(|&owner| owner).count();
        assert_eq!(owners, 1);
    }
}
