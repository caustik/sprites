//! File icons share the thumbnail path. Center a native pose when one fits
//! and let the rendering helper supply a smaller portrait otherwise.

use crate::{Provider_Impl, boundary};
use sprites_windows::icon::{centered, fox_pixels, portrait};
use std::path::Path;
use windows::Win32::Foundation::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::HICON;
use windows::core::{HRESULT, Owned, PCWSTR, PWSTR, Result};

const E_PENDING: HRESULT = HRESULT(0x8000000a_u32 as i32);

impl IExtractIconW_Impl for Provider_Impl {
    fn GetIconLocation(&self, flags: u32, name: PWSTR, capacity: u32, index: *mut i32, output: *mut u32) -> Result<()> {
        boundary(|| {
            if name.is_null() || index.is_null() || output.is_null() {
                return Err(E_POINTER.into());
            }
            // Let Explorer use its neutral placeholder while it prepares the
            // per-file image. No pack should become the fallback for its type.
            if flags & GIL_DEFAULTICON != 0 {
                return Err(S_FALSE.into());
            }
            if flags & GIL_ASYNC != 0 {
                return Err(E_PENDING.into());
            }
            self.copy_path(name, capacity)?;
            unsafe {
                *index = 0;
                *output = GIL_NOTFILENAME | GIL_PERINSTANCE;
            }
            Ok(())
        })
    }

    fn Extract(&self, _: &PCWSTR, _: u32, large: *mut HICON, small: *mut HICON, sizes: u32) -> Result<()> {
        boundary(|| {
            for slot in [large, small] {
                if !slot.is_null() {
                    unsafe { *slot = HICON::default() };
                }
            }
            if large == small {
                return Err(E_INVALIDARG.into());
            }
            let requested = [(large, sizes & 0xffff), (small, sizes >> 16)];
            if requested.iter().any(|(slot, edge)| !slot.is_null() && !(1..=512).contains(edge)) {
                return Err(E_INVALIDARG.into());
            }
            let edges = requested.map(|(slot, edge)| if slot.is_null() { 0 } else { edge });
            let frames = crate::source::frames(self.path()?, &edges).map_err(|_| E_FAIL)?;
            // Transfer ownership only when both requested handles have been made.
            let mut handles = [None, None];
            let slots = edges.into_iter().enumerate().filter(|(_, edge)| *edge > 0);
            for ((i, edge), frame) in slots.zip(frames) {
                let pixels = frame.bgra.chunks_exact(4).map(|p| u32::from_le_bytes(p.try_into().unwrap()));
                let icon = HICON(centered(edge as usize, frame.width as usize, frame.height as usize, pixels));
                if icon.is_invalid() {
                    return Err(E_FAIL.into());
                }
                handles[i] = Some(unsafe { Owned::new(icon) });
            }
            for ((slot, _), handle) in requested.into_iter().zip(handles) {
                if let Some(mut icon) = handle {
                    unsafe { *slot = std::mem::take(&mut *icon) };
                }
            }
            Ok(())
        })
    }
}

pub(super) fn badge(sprite: &sprites::Sprite, path: &Path, size: usize) -> (usize, Vec<u32>) {
    match sprite.badge().unwrap_or("") {
        "fox" => fox_pixels(size),
        "star" => portrait(
            &[
                b"       ##       ",
                b"      #ww#    t ",
                b"      #wo#   t*t",
                b"     #wwoo#   t ",
                b" ####wwooo##### ",
                b"#wwwwwwoooooooy#",
                b" #wooooooooooy# ",
                b"  #oo#oooo#oy#  ",
                b"   #o#oooo#y#   ",
                b"   #oooooooy#   ",
                b"  #oooooooyyy#  ",
                b"  #ooooyyyyry#  ",
                b"  #ooyy##yryr#  ",
                b"  #oy##  ##rr#  ",
                b"  ###      ###  ",
                b"                ",
            ],
            0xffdf59,
        ),
        "wisp" => portrait(
            &[
                b"       ##       ",
                b"     ##oo#      ",
                b"    #o***o##    ",
                b"   #o*****oo#   ",
                b"  #o********o#  ",
                b"  #***#**#***#  ",
                b"##o***#**#***o##",
                b"#to**********ot#",
                b" #so********os# ",
                b"  #to******ot#  ",
                b"   #stooooot#   ",
                b"    ##sttt##    ",
                b"      #ot#      ",
                b"     #tt#       ",
                b"     ###        ",
                b"                ",
            ],
            0x99faff,
        ),
        name if name == "heart" || path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("spi")) => portrait(
            &[
                b"            t ",
                b"  ###   ###  t",
                b" #woo###ooo#  ",
                b"#w**oo#ooooo# ",
                b"#w*ooooooooo# ",
                b"#wooooooooor# ",
                b"#ooooooooorr# ",
                b" #ooooooorr#  ",
                b"  #ooooorr#   ",
                b"   #ooorr#    ",
                b" t  #orr#     ",
                b"t*t  #r#      ",
                b" t    #       ",
                b"              ",
            ],
            0xff5776,
        ),
        _ => portrait(
            &[
                b"  ##      ##  ",
                b"  #o#    #o#  ",
                b"   ########   ",
                b"  #wwwooooo#  ",
                b" #wooooooooo# ",
                b" #oo**oo**oo# ",
                b"#ooo*#oo*#ooo#",
                b"#ooo##oo##ooo#",
                b"#oooooooooooo#",
                b" #oowwwwwwoo# ",
                b"  #wwwwwwww#  ",
                b"  ##########  ",
                b"  #oo#  #oo#  ",
                b"  ####  ####  ",
            ],
            accent(sprite),
        ),
    }
}

fn accent(sprite: &sprites::Sprite) -> u32 {
    let mut color = 0x79b9dd;
    let mut saturation = 0;
    if let Some(frame) = sprite.thumbnail(256) {
        for pixel in frame.pixels() {
            let [r, g, b, a] = pixel.0;
            let chroma = r.max(g).max(b) - r.min(g).min(b);
            if a == 255 && chroma > saturation {
                saturation = chroma;
                color = u32::from_be_bytes([0, r, g, b]);
            }
        }
    }
    color
}
