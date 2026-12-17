//! Small, hand-drawn portraits shared by the taskbar and file icons.

use crate::portrait;
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::HiDpi::GetSystemMetricsForDpi;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// Own the two handles Windows borrows for a caption and the task switcher.
pub struct WindowIcons {
    small: HICON,
    large: HICON,
}

impl WindowIcons {
    /// Supply both sizes at the current monitor's density.
    ///
    /// # Safety
    /// The window must belong to the calling thread. Retain the returned pair
    /// until the window is destroyed or the next pair has replaced it.
    pub unsafe fn attach(hwnd: HWND, dpi: u32) -> Self {
        let make = |metric| application(unsafe { GetSystemMetricsForDpi(metric, dpi) }.max(16) as usize);
        let icons = Self { small: make(SM_CXSMICON), large: make(SM_CXICON) };
        unsafe {
            SendMessageW(hwnd, WM_SETICON, ICON_SMALL as usize, icons.small as isize);
            SendMessageW(hwnd, WM_SETICON, ICON_BIG as usize, icons.large as isize);
        }
        icons
    }
}

impl Drop for WindowIcons {
    fn drop(&mut self) {
        unsafe {
            DestroyIcon(self.small);
            DestroyIcon(self.large);
        }
    }
}

/// Create a native fox portrait for the caller to release with DestroyIcon.
pub fn fox(size: usize, paused: bool) -> HICON {
    let (width, pixels) = portrait::fox(size, paused);
    centered(size, width, width, pixels.into_iter())
}

/// Create an application icon for the caller to release with DestroyIcon.
pub fn application(size: usize) -> HICON {
    if !(16..=512).contains(&size) {
        return null_mut();
    }
    centered(size, size, size, portrait::application(size).into_iter())
}

/// Return the native fox artwork for a file icon.
pub fn fox_pixels(size: usize) -> (usize, Vec<u32>) {
    portrait::fox(size, false)
}

/// Return the native ARGB pixels of a hand-drawn file icon.
pub fn portrait<const N: usize>(rows: &[&[u8; N]; N], accent: u32) -> (usize, Vec<u32>) {
    (N, portrait::pixels(rows, accent).collect())
}

/// Center complete, premultiplied ARGB artwork without resizing it. The caller
/// owns the returned icon. Invalid sizes and creation failures return null.
pub fn centered(size: usize, width: usize, height: usize, pixels: impl Iterator<Item = u32>) -> HICON {
    if size > 512 || width == 0 || height == 0 || width.max(height) > size {
        return null_mut();
    }
    // The monochrome transparency mask has word-aligned rows.
    let stride = size.div_ceil(16) * 2;
    let mut mask = vec![0xffu8; stride * size];
    let mut color = vec![0u32; size * size];
    for (i, pixel) in pixels.take(width * height).enumerate() {
        if pixel >> 24 != 0 {
            let x = (size - width) / 2 + i % width;
            let y = (size - height) / 2 + i / width;
            color[y * size + x] = pixel;
            mask[y * stride + x / 8] &= !(0x80 >> (x % 8));
        }
    }
    unsafe { CreateIcon(null_mut(), size as i32, size as i32, 1, 32, mask.as_ptr(), color.as_ptr().cast()) }
}
