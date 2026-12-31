//! A captured preview is only a temporary layered window. Admission into
//! the scene happens once, on release, through the normal pack loader.

use super::super::{View as SpriteView, pointer_press};
use super::*;
use sprites::PointerPress;

pub(super) struct Pickup {
    index: usize,
    pick: Pick,
    source: RECT,
    press: PointerPress,
    offset: POINT,
    ghost: Option<SpriteView>,
    shadows: bool,
}

impl Pickup {
    fn new(index: usize, pick: Pick, source: RECT, start: POINT, image: &RgbaImage, dpi: i32, shadows: bool) -> Option<Self> {
        let stage = paint::stage(source.right - source.left, source.bottom - source.top, dpi);
        let local = POINT { x: start.x - source.left, y: start.y - source.top };
        if unsafe { PtInRect(&stage, local) } == 0 {
            return None;
        }
        let origin = paint::origin(stage, image);
        let (width, height) = (image.width() as i32, image.height() as i32);
        let mut offset = POINT { x: local.x - origin.x, y: local.y - origin.y };
        if !(0..width).contains(&offset.x) || !(0..height).contains(&offset.y) {
            offset = POINT { x: width / 2, y: height / 2 };
        }
        let press = pointer_press(start, dpi as u32);
        Some(Self { index, pick, source, press, offset, ghost: None, shadows })
    }

    fn moved(&self, point: POINT) -> bool {
        self.ghost.is_some() || self.press.moved((point.x, point.y))
    }

    fn position(&self, point: POINT) -> (i32, i32) {
        (point.x - self.offset.x, point.y - self.offset.y)
    }

    fn follow(&mut self, point: POINT, image: Arc<RgbaImage>) -> Result<()> {
        let position = self.position(point);
        let ghost = match &mut self.ghost {
            Some(ghost) => ghost,
            None => self.ghost.insert(SpriteView::new(position, &image, WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT)?),
        };
        ghost.preview(position, image, self.shadows)
    }

    pub(super) fn animate(&mut self, index: usize, image: &Arc<RgbaImage>) -> Result<()> {
        if self.index == index
            && let Some(ghost) = &mut self.ghost
        {
            ghost.preview(ghost.position, Arc::clone(image), self.shadows)?;
        }
        Ok(())
    }

    fn release(&self, point: POINT, library: RECT) -> Option<Command> {
        if !self.moved(point) {
            return (unsafe { PtInRect(&self.source, point) } != 0).then_some(Command::Invite(self.pick));
        }
        (unsafe { PtInRect(&library, point) } == 0).then(|| Command::Place(self.pick, self.position(point)))
    }
}

impl View {
    pub(super) fn lifted(&self) -> Option<usize> {
        self.pickup.as_ref().filter(|p| p.ghost.is_some()).map(|p| p.index)
    }
}

fn pointer(msg: &MSG) -> Result<POINT> {
    let mut point = POINT { x: msg.lParam as i16 as i32, y: (msg.lParam >> 16) as i16 as i32 };
    ensure!(unsafe { ClientToScreen(msg.hwnd, &mut point) } != 0, "Could not locate the pointer");
    Ok(point)
}

impl Browser {
    pub(super) fn begin_pickup(&self, msg: &MSG, slot: usize) -> Result<bool> {
        let point = pointer(msg)?;
        let mut source = RECT::default();
        if unsafe { GetWindowRect(msg.hwnd, &mut source) } == 0 {
            return Ok(false);
        }
        let pickup = {
            let v = self.view.borrow();
            let Some(index) = v.range().nth(slot).filter(|_| v.settings.room) else { return Ok(false) };
            let Some(image) = v.tiles.get(&index).and_then(|t| t.image.as_ref()) else { return Ok(false) };
            Pickup::new(index, v.catalog.cards[index].pick, source, point, image, v.layout.dpi, v.settings.shadows)
        };
        let Some(pickup) = pickup else { return Ok(false) };
        unsafe {
            SetFocus(msg.hwnd);
            SetCapture(self.hwnd);
            if GetCapture() != self.hwnd {
                return Ok(false);
            }
        }
        self.view.borrow_mut().pickup = Some(pickup);
        Ok(true)
    }

    fn redraw_pickup(&self) {
        unsafe {
            InvalidateRect(self.hwnd, null(), 0);
            InvalidateRect(self.child(GRID), null(), 0);
        }
    }

    pub(super) fn cancel_pickup(&self) {
        let pickup = self.view.try_borrow_mut().ok().and_then(|mut v| v.pickup.take());
        if let Some(pickup) = pickup {
            if let Some(ghost) = pickup.ghost {
                // Remove the temporary window before returning mouse input.
                drop(ghost);
                self.redraw_pickup();
            }
            if unsafe { GetCapture() } == self.hwnd {
                unsafe { ReleaseCapture() };
            }
        }
    }

    pub(super) fn move_pickup(&self, msg: &MSG) -> Result<Option<Command>> {
        if unsafe { GetCapture() } != self.hwnd {
            self.cancel_pickup();
            return Ok(None);
        }
        let point = pointer(msg)?;
        let mut v = self.view.borrow_mut();
        let View { pickup, tiles, .. } = &mut *v;
        let Some(pickup) = pickup else { return Ok(None) };
        if msg.message == WM_LBUTTONUP {
            let mut bounds = RECT::default();
            ensure!(unsafe { GetWindowRect(self.hwnd, &mut bounds) } != 0, "Could not locate the library");
            return Ok(pickup.release(point, bounds));
        }
        if pickup.moved(point)
            && let Some(image) = tiles.get(&pickup.index).and_then(|tile| tile.image.clone())
        {
            if pickup.ghost.is_none() {
                self.redraw_pickup();
            }
            pickup.follow(point, image)?;
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PICK: Pick = Pick::Named { collection: 2, entry: 7 };

    #[test]
    fn library_and_desktop_drags_start_at_the_same_windows_distances() {
        use sprites::{Character, Desktop, Original};

        let library = RECT { left: 0, top: 0, right: 800, bottom: 600 };
        let desktop = Desktop::new([[0, 0, 800, 600]]).unwrap();
        let pip = Original::Pip.load().unwrap();
        let origin = (270, 145);
        for dpi in [96, 144, 192] {
            let side = px(180, dpi);
            let card = RECT { left: 200, top: 100, right: 200 + side, bottom: 100 + side };
            let press = POINT { x: 290, y: 160 };
            let pickup = Pickup::new(0, PICK, card, press, &RgbaImage::new(38, 33), dpi, true).unwrap();
            let (dx, dy) = pickup.press.threshold;
            let click = POINT { x: press.x + dx as i32 - 1, y: press.y + dy as i32 - 1 };
            for (point, moved) in [(click, false), (POINT { x: click.x + 1, ..click }, true), (POINT { y: click.y + 1, ..click }, true)] {
                let mut body = Character::new(&pip, &desktop, origin, None);
                body.press_displayed(pointer_press(press, dpi as u32), origin, Duration::ZERO);
                body.release((point.x, point.y), &desktop, Duration::from_millis(40));
                assert_eq!(body.position() != origin, moved);
                assert_eq!(pickup.release(point, library), (!moved).then_some(Command::Invite(PICK)));
            }
            assert_eq!(pickup.release(POINT { x: 520, y: 160 }, library), None);
        }
    }

    #[test]
    fn pickup_keeps_the_grabbed_pixel_even_on_clipped_artwork_and_secondary_displays() {
        let library = RECT { left: -1000, top: 0, right: 0, bottom: 800 };
        let target = POINT { x: -1340, y: -660 };
        for dpi in [96, 144, 192] {
            let size = px(180, dpi);
            let card = RECT { left: -900, top: 100, right: -900 + size, bottom: 100 + size };
            for (width, height) in [(38, 33), (512, 440)] {
                let image = RgbaImage::new(width, height);
                let origin = paint::origin(paint::stage(size, size, dpi), &image);
                let (x, y) = (width as i32 / 2 + 5, height as i32 / 2 - 4);
                let press = POINT { x: card.left + origin.x + x, y: card.top + origin.y + y };
                let pickup = Pickup::new(0, PICK, card, press, &image, dpi, true).unwrap();
                assert_eq!(pickup.release(target, library), Some(Command::Place(PICK, (target.x - x, target.y - y))));
                let caption = POINT { y: card.bottom - 10, ..press };
                assert!(Pickup::new(0, PICK, card, caption, &image, dpi, true).is_none());
            }
        }
    }
}
