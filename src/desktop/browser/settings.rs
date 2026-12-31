//! Read the live desktop for display. Only the session applies or saves a change.

use super::*;
use crate::desktop::World;
use crate::settings::Setting;
use sprites::{Gravity, Scene, ScreenEdges};
use sprites_relay::{Client, Endpoint};
use windows_sys::Win32::UI::Controls::{
    ICC_BAR_CLASSES, INITCOMMONCONTROLSEX, InitCommonControlsEx, TBM_SETPAGESIZE, TBM_SETPOS, TBM_SETRANGE, TBS_NOTICKS, TRACKBAR_CLASSW,
};

const TBM_GETPOS: u32 = WM_USER;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::desktop) struct Settings {
    pub(super) room: bool,
    pub(super) connection: Connection,
    relay: Option<&'static str>,
    auto_move: bool,
    always_on_top: bool,
    pub(super) shadows: bool,
    pub(super) limit: usize,
    gravity: Gravity,
    edges: ScreenEdges,
}

pub(super) const CHOICES: [(&str, Setting); 6] = [
    ("On", Setting::Gravity(Gravity::On)),
    ("Off", Setting::Gravity(Gravity::Off)),
    ("Toward mouse", Setting::Gravity(Gravity::Mouse)),
    ("Bounce", Setting::Edges(ScreenEdges::Bounce)),
    ("Wrap sides", Setting::Edges(ScreenEdges::WrapSides)),
    ("Wrap all edges", Setting::Edges(ScreenEdges::Wrap)),
];

impl Settings {
    pub(in crate::desktop) fn read(world: &World, relay: Option<&Endpoint>) -> Self {
        Self::from_client(&world.client, world.always_on_top, world.shadows, relay)
    }

    fn from_client(client: &Client, always_on_top: bool, shadows: bool, relay: Option<&Endpoint>) -> Self {
        let scene = &client.scene;
        Self {
            room: scene.can_add(1),
            connection: client.connection(),
            relay: relay.map(|endpoint| if endpoint.hosted() { "Hosted relay" } else { "Local relay" }),
            auto_move: scene.auto_move(),
            always_on_top,
            shadows,
            limit: scene.sprite_limit(),
            gravity: scene.gravity(),
            edges: scene.screen_edges(),
        }
    }

    pub(super) fn switch(self, id: usize) -> (&'static str, bool) {
        match id {
            AUTO_MOVE => ("Auto move", self.auto_move),
            ON_TOP => ("Always on top", self.always_on_top),
            SHADOWS => ("Show shadows", self.shadows),
            NETWORK => (self.relay.unwrap_or("Join the public network"), self.connection != Connection::Offline),
            _ => unreachable!(),
        }
    }

    #[cfg(test)]
    pub(super) fn online_preview() -> Self {
        Self { connection: Connection::Online(5), edges: ScreenEdges::WrapSides, ..Self::default() }
    }

    pub(super) fn network_hint(self, compact: bool) -> &'static str {
        if self.relay.is_some() {
            "This relay only applies to this session."
        } else if matches!(self.connection, Connection::Online(_)) {
            "Toss a sprite upward or drop it on the taskbar."
        } else if compact {
            "Anyone online can send you a sprite."
        } else {
            "Anyone online can throw a sprite onto your desktop."
        }
    }

    pub(super) fn selected(self, setting: Setting) -> bool {
        match setting {
            Setting::Gravity(value) => value == self.gravity,
            Setting::Edges(value) => value == self.edges,
        }
    }
}

#[cfg(test)]
impl Default for Settings {
    fn default() -> Self {
        let scene = sprites::Scene::new(sprites::Desktop::new([[0, 0, 640, 480]]).unwrap());
        Self::from_client(&Client::new(scene), true, true, None)
    }
}

impl Browser {
    pub(super) fn create_slider(&self, limit: usize) -> Result<()> {
        let classes = INITCOMMONCONTROLSEX { dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32, dwICC: ICC_BAR_CLASSES };
        if unsafe { InitCommonControlsEx(&classes) } == 0 {
            return Err(io::Error::last_os_error().into());
        }
        let slider = self.create(LIMIT, TRACKBAR_CLASSW, "Sprite limit", TBS_NOTICKS)?;
        unsafe {
            SendMessageW(slider, TBM_SETRANGE, 0, ((Scene::MAX_CHARACTERS as isize) << 16) | 1);
            SendMessageW(slider, TBM_SETPAGESIZE, 0, 32);
        }
        self.set_limit(limit);
        Ok(())
    }

    pub(super) fn limit(&self) -> usize {
        unsafe { SendMessageW(self.child(LIMIT), TBM_GETPOS, 0, 0) as usize }
    }

    pub(super) fn set_limit(&self, limit: usize) {
        unsafe {
            SendMessageW(self.child(LIMIT), TBM_SETPOS, 1, limit as isize);
            InvalidateRect(self.hwnd, null(), 0);
        }
    }

    // Native controls expose their current values even when owner-drawn.
    pub(super) fn sync_settings(&self) {
        let settings = self.view.borrow().settings;
        let name = |id, text: String| unsafe {
            let hwnd = self.child(id);
            SetWindowTextW(hwnd, wide(&text).as_ptr());
            InvalidateRect(hwnd, null(), 0);
        };
        name(STATUS, tray::status(settings.connection));
        for id in [AUTO_MOVE, ON_TOP, SHADOWS, NETWORK] {
            let (label, on) = settings.switch(id);
            let state = if on { "On" } else { "Off" };
            name(id, format!("{label}, {state}"));
        }
        for (index, (label, setting)) in CHOICES.into_iter().enumerate() {
            let group = if matches!(setting, Setting::Gravity(_)) { "Gravity" } else { "Screen edges" };
            let state = if settings.selected(setting) { ", selected" } else { "" };
            name(GRAVITY + index, format!("{group}, {label}{state}"));
        }
    }

    pub(super) fn setting_command(&self, id: usize) -> Option<Command> {
        let settings = self.view.borrow().settings;
        Some(match id {
            AUTO_MOVE => Command::AutoMove(!settings.auto_move),
            ON_TOP => Command::AlwaysOnTop(!settings.always_on_top),
            SHADOWS => Command::Shadows(!settings.shadows),
            LIMIT => Command::SpriteLimit(self.limit()),
            GRAVITY..=LAST_EDGE => Command::Setting(CHOICES[id - GRAVITY].1),
            NETWORK => {
                if settings.connection == Connection::Offline {
                    Command::Relay
                } else {
                    Command::Offline
                }
            }
            EXPLORER => Command::Explorer,
            _ => return None,
        })
    }
}

impl Layout {
    // The switches and choices share one row height. The last two rows also have a hint.
    pub(super) fn settings_row(self, id: usize) -> [i32; 4] {
        let top = if self.height < 460 { 54 } else { 72 };
        let detail = ((self.height - 374) / 10 + 50).clamp(50, 71);
        let row = ((self.height - top - 2 * detail - 26) / 6).clamp(32, 52);
        let (y, height) = match id {
            AUTO_MOVE..=LIMIT => (top + (id - AUTO_MOVE) as i32 * row, row),
            GRAVITY => (top + 4 * row, row),
            EDGES => (top + 5 * row, row),
            NETWORK => (top + 6 * row + 14, detail),
            EXPLORER => (top + 6 * row + 14 + detail, detail),
            _ => unreachable!(),
        };
        [Self::X, y, self.width - Self::X - 24, height]
    }

    pub(super) fn settings_bounds(self, id: usize) -> [i32; 4] {
        let group = match id {
            GRAVITY..EDGES => GRAVITY,
            EDGES..=LAST_EDGE => EDGES,
            _ => id,
        };
        let [x, y, width, height] = self.settings_row(group);
        let pad = if self.compact() { 12 } else { 18 };
        let right = x + width - pad;
        let h = (height - 4).min(32);
        let top = y + (height - h) / 2;
        match group {
            AUTO_MOVE | ON_TOP | SHADOWS | NETWORK => [x + pad - 7, y + 2, width - 2 * pad + 14, height - 4],
            LIMIT => {
                let left = x + pad + 108;
                [left, top, right - left - 56, h]
            }
            EXPLORER => [right - 106, top, 106, h],
            GRAVITY | EDGES => {
                let widths = match (group, self.compact()) {
                    (GRAVITY, true) => [49, 49, 110],
                    (GRAVITY, false) => [58, 58, 129],
                    (_, true) => [66, 80, 104],
                    _ => [84, 97, 123],
                };
                let i = id - group;
                [right - widths[i..].iter().sum::<i32>(), top, widths[i], h]
            }
            _ => unreachable!(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn label(browser: &Browser, id: usize) -> String {
        let mut text = [0; 128];
        let len = unsafe { GetWindowTextW(browser.child(id), text.as_mut_ptr(), text.len() as i32) };
        String::from_utf16_lossy(&text[..len as usize])
    }

    #[test]
    fn live_controls_follow_the_scene_even_at_capacity() {
        let library = Library::default();
        let mut client = Client::new(sprites::Scene::new(sprites::Desktop::new([[0, 0, 640, 480]]).unwrap()));
        client.scene.add(&Pack::PIP.load().unwrap(), (10, 100), None, None);
        let browser = Browser::new(&library, Settings::default(), |_, _| Ok(())).unwrap();
        let activate = |id| browser.action(id, &library).unwrap();
        for (auto_move, top, shadows, limit, gravity, edges) in [
            (false, true, true, 1, Gravity::Off, ScreenEdges::Wrap),
            (true, false, true, 7, Gravity::Mouse, ScreenEdges::WrapSides),
            (true, true, false, 10, Gravity::On, ScreenEdges::Bounce),
        ] {
            client.scene.set_auto_move(auto_move);
            client.scene.set_sprite_limit(limit);
            client.scene.set_gravity(gravity);
            client.choose_edges(edges);
            browser.update(&library, Settings::from_client(&client, top, shadows, None), Duration::ZERO).unwrap();
            assert_eq!(activate(OPEN), (limit > 1).then_some(Command::Open));
            for id in [OPEN, SURPRISE, CARD] {
                assert_eq!(unsafe { IsWindowEnabled(browser.child(id)) } != 0, limit > 1);
            }
            assert_eq!(activate(SETTINGS), None);
            assert_eq!(activate(AUTO_MOVE), Some(Command::AutoMove(!auto_move)));
            assert_eq!(activate(ON_TOP), Some(Command::AlwaysOnTop(!top)));
            assert_eq!(activate(SHADOWS), Some(Command::Shadows(!shadows)));
            assert_eq!(browser.limit(), limit);
            assert_eq!(activate(LIMIT), Some(Command::SpriteLimit(limit)));
            assert_eq!(activate(EXPLORER), Some(Command::Explorer));
            let mut selected = Vec::new();
            for (index, (_, choice)) in CHOICES.iter().enumerate() {
                let id = GRAVITY + index;
                assert_eq!(activate(id), Some(Command::Setting(*choice)));
                if label(&browser, id).ends_with(", selected") {
                    selected.push(*choice);
                }
            }
            assert_eq!(selected, [Setting::Gravity(gravity), Setting::Edges(edges)]);
            assert_eq!(activate(EXIT), Some(Command::Quit));
            activate(LIBRARY);
        }
    }

    #[test]
    fn the_limit_slider_steps_by_one_and_reaches_both_ends() {
        let library = Library::default();
        let browser = Browser::new(&library, Settings::default(), |_, _| Ok(())).unwrap();
        browser.action(SETTINGS, &library).unwrap();
        let slider = browser.child(LIMIT);
        assert_eq!(browser.limit(), Scene::MAX_CHARACTERS);
        for (key, value) in [(VK_HOME, 1), (VK_RIGHT, 2), (VK_END, Scene::MAX_CHARACTERS), (VK_LEFT, Scene::MAX_CHARACTERS - 1)] {
            let mut message = MSG::default();
            unsafe {
                SendMessageW(slider, WM_KEYDOWN, key as usize, 0);
                SendMessageW(slider, WM_KEYUP, key as usize, 0);
                assert_ne!(PeekMessageW(&mut message, browser.hwnd, ACTION, ACTION, PM_REMOVE), 0);
            }
            assert_eq!(browser.handle(&message, &library).unwrap(), Some(Command::SpriteLimit(value)));
        }
    }

    #[test]
    fn network_status_and_action_follow_the_current_relay() {
        let library = Library::default();
        let client = Client::new(sprites::Scene::new(sprites::Desktop::new([[0, 0, 640, 480]]).unwrap()));
        let local = "127.0.0.1:7171".parse().unwrap();
        let hosted = "wss://relay.example/v2".parse().unwrap();
        let browser = Browser::new(&library, Settings::default(), |_, _| Ok(())).unwrap();
        browser.action(STATUS, &library).unwrap();
        for (relay, title) in [(None, "Join the public network"), (Some(&local), "Local relay"), (Some(&hosted), "Hosted relay")] {
            for (connection, status, command) in [
                (Connection::Connecting, "Waiting for relay", Command::Offline),
                (Connection::Online(2), "2 online", Command::Offline),
                (Connection::Offline, "Offline", Command::Relay),
            ] {
                let settings = Settings { connection, ..Settings::from_client(&client, true, true, relay) };
                browser.update(&library, settings, Duration::ZERO).unwrap();
                assert_eq!(label(&browser, STATUS), status);
                assert!(label(&browser, NETWORK).starts_with(title));
                assert_eq!(browser.action(NETWORK, &library).unwrap(), Some(command));
            }
        }
    }

    #[test]
    fn controls_fit_the_compact_and_full_layouts_at_each_density() {
        for dpi in [96, 120, 144, 192] {
            for (width, height) in [(638, 374), (757, 429), (758, 430), (856, 514), (1084, 661)] {
                let l = Layout::new(width, height, dpi, false, 19);
                for count in [1, 2, 20] {
                    let bounds = |id| l.bounds(id, count);
                    let bottom = |id| bounds(id)[1] + bounds(id)[3];
                    let mut previous = 0;
                    for id in [LIBRARY, SETTINGS, SOURCES, ADD, STATUS, EXIT] {
                        assert!(bounds(id)[1] >= previous);
                        previous = bottom(id);
                    }
                    assert!(previous <= px(height, dpi));
                    for id in AUTO_MOVE..=EXPLORER {
                        let [x, y, w, h] = bounds(id);
                        assert!(x >= px(Layout::X, dpi) && x + w < px(width, dpi));
                        assert!(y > 0 && h >= px(28, dpi) && bottom(id) < px(height, dpi));
                    }
                    for row in [[OPEN, MODE, SURPRISE], [GRAVITY, GRAVITY + 1, GRAVITY + 2], [EDGES, EDGES + 1, LAST_EDGE]] {
                        for pair in row.windows(2) {
                            let [x, _, w, _] = bounds(pair[0]);
                            assert!(x + w <= bounds(pair[1])[0]);
                        }
                    }
                }
            }
        }
    }
}
