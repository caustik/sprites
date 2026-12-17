//! Only key transitions delivered to a focused sprite count. Track aliases separately.

use sprites::{Controls, Id, Scene};
use std::collections::HashSet;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_A, VK_D, VK_DOWN, VK_LEFT, VK_RIGHT, VK_S, VK_SPACE, VK_UP, VK_W};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

// Focus changes are sent synchronously to the window procedure. Relay them to the scene owner.
pub(super) const FOCUS_CHANGED: u32 = WM_APP + 2;

#[derive(Default)]
pub(super) struct Keyboard {
    owner: Option<Id>,
    held: HashSet<u16>,
}

impl Keyboard {
    pub(super) fn release_keys(&mut self, scene: &mut Scene) {
        self.held.clear();
        scene.control(self.owner.map(|id| (id, Controls::default())));
    }

    pub(super) fn handle(&mut self, scene: &mut Scene, focus: Option<Id>, message: &MSG) {
        if focus != self.owner
            || message.message == WM_RBUTTONUP
            || (message.message == FOCUS_CHANGED && message.wParam == WM_KILLFOCUS as usize)
        {
            self.held.clear();
            self.owner = focus;
        }
        let key = message.wParam as u16;
        if focus.is_some() && matches!(key, VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_A | VK_D | VK_W | VK_S | VK_SPACE) {
            match message.message {
                // Ignore repeats, including keys held before this character took focus.
                WM_KEYDOWN if message.lParam & (1 << 30) == 0 => {
                    self.held.insert(key);
                }
                WM_KEYUP | WM_SYSKEYUP => {
                    self.held.remove(&key);
                }
                _ => {}
            }
        }
        let down = |key| self.held.contains(&key);
        scene.control(focus.map(|id| {
            (
                id,
                Controls {
                    left: down(VK_LEFT) || down(VK_A),
                    right: down(VK_RIGHT) || down(VK_D),
                    up: down(VK_UP) || down(VK_W),
                    down: down(VK_DOWN) || down(VK_S),
                    jump: down(VK_SPACE),
                },
            )
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sprites::{Desktop, Sprite};
    use std::time::Duration;

    // Feed the message adapter directly. No keys are sent to the desktop.
    fn key(message: u32, code: u16) -> MSG {
        MSG { message, wParam: code as usize, ..Default::default() }
    }

    #[test]
    fn aliases_and_focus_changes_cannot_leave_a_key_stuck() {
        let sprite = Sprite::load("examples/pip.spr").unwrap();
        let mut scene = Scene::new(Desktop::new([[0, 0, 1280, 600]]).unwrap());
        let a = scene.add(&sprite, (70, 567), None, None);
        let b = scene.add(&sprite, (730, 567), None, None);
        let mut keyboard = Keyboard::default();
        keyboard.handle(&mut scene, Some(a), &key(WM_KEYDOWN, VK_D));
        keyboard.handle(&mut scene, Some(a), &key(WM_KEYDOWN, VK_RIGHT));
        keyboard.handle(&mut scene, Some(a), &key(WM_KEYUP, VK_D));
        scene.advance(Duration::from_millis(220));
        assert!(scene.get(a).unwrap().position().0 > 95);
        let repeat = MSG { lParam: 1 << 30, ..key(WM_KEYDOWN, VK_RIGHT) };
        keyboard.handle(&mut scene, Some(b), &repeat);
        scene.advance(Duration::from_millis(450));
        let stopped = scene.get(a).unwrap().position();
        assert_eq!(scene.get(b).unwrap().position(), (730, 567));
        keyboard.handle(&mut scene, Some(b), &key(WM_KEYDOWN, VK_A));
        scene.advance(Duration::from_millis(660));
        assert!(scene.get(b).unwrap().position().0 < 710);
        assert_eq!(scene.get(a).unwrap().position(), stopped);
        keyboard.handle(&mut scene, None, &key(FOCUS_CHANGED, WM_KILLFOCUS as u16));
        scene.advance(Duration::from_millis(880));
        let stopped = scene.get(b).unwrap().position();
        keyboard.handle(&mut scene, None, &key(WM_KEYDOWN, VK_SPACE));
        scene.advance(Duration::from_millis(1100));
        assert_eq!(scene.get(b).unwrap().position(), stopped);
    }

    #[test]
    fn a_menu_focus_loss_or_wake_needs_a_fresh_press_to_resume_movement() {
        let sprite = Sprite::load("examples/pip.spr").unwrap();
        for interruption in [Some(key(WM_RBUTTONUP, 0)), Some(key(FOCUS_CHANGED, WM_KILLFOCUS as u16)), None] {
            let mut scene = Scene::new(Desktop::new([[0, 0, 900, 600]]).unwrap());
            let id = scene.add(&sprite, (400, 567), None, None);
            let mut keyboard = Keyboard::default();
            let right = key(WM_KEYDOWN, VK_D);
            keyboard.handle(&mut scene, Some(id), &right);
            scene.advance(Duration::from_millis(200));
            if let Some(event) = interruption {
                // When we process the queued notification, focus may already be back.
                keyboard.handle(&mut scene, Some(id), &event);
            } else {
                keyboard.release_keys(&mut scene);
            }
            scene.advance(Duration::from_millis(420));
            let stopped = scene.get(id).unwrap().position();
            keyboard.handle(&mut scene, Some(id), &MSG { lParam: 1 << 30, ..right });
            scene.advance(Duration::from_millis(640));
            assert_eq!(scene.get(id).unwrap().position(), stopped);
            keyboard.handle(&mut scene, Some(id), &right);
            scene.advance(Duration::from_millis(840));
            assert!(scene.get(id).unwrap().position().0 > stopped.0 + 20);
        }
    }

    #[test]
    fn movement_and_jump_aliases_are_local_to_the_receiver() {
        let sprite = Sprite::load("examples/pip.spr").unwrap();
        for code in [VK_LEFT, VK_A, VK_UP, VK_W, VK_SPACE, VK_S, VK_DOWN] {
            let desktop = Desktop::new([[0, 0, 900, 700]]).unwrap().with_windows(vec![sprites::Window {
                id: 3,
                bounds: [0, 450, 900, 600],
                solid: true,
            }]);
            let mut scene = Scene::new(desktop);
            let id = scene.add(&sprite, (400, 417), None, None);
            let mut keyboard = Keyboard::default();
            keyboard.handle(&mut scene, Some(id), &key(WM_KEYDOWN, code));
            scene.advance(Duration::from_millis(150));
            let (x, y) = scene.get(id).unwrap().position();
            match code {
                VK_S | VK_DOWN => assert!(y > 417),
                VK_A | VK_LEFT => assert!(x < 400),
                _ => assert!(y < 417),
            }
        }
    }
}
