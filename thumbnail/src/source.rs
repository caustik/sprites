//! Explorer supplies one absolute definition path. Only the sibling helper
//! opens the pack. Its reply is one thumbnail or a pair of native icon images.

use anyhow::{Context, Result, ensure};
use sprites::Sprite;
use std::io::{Read, Write};
use std::path::Path;

pub(super) const MAX_EDGE: u32 = 1024;

pub(super) struct Frame {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

impl Frame {
    fn read(input: &mut &[u8], edge: u32) -> Result<Self> {
        let mut word = [0u8; 4];
        input.read_exact(&mut word)?;
        let width = u32::from_le_bytes(word);
        input.read_exact(&mut word)?;
        let height = u32::from_le_bytes(word);
        ensure!(width.min(height) > 0 && width.max(height) <= edge.min(MAX_EDGE), "Invalid preview size");
        let count = (width * height * 4) as usize;
        let bgra = input.split_off(..count).context("Incomplete preview")?.to_vec();
        Ok(Self { width, height, bgra })
    }
}

/// Render a single local pack for the DLL. One size requests a thumbnail.
/// Two sizes request large and small icons, with zero for an unused slot.
pub fn render(path: &Path, sizes: &[u32], mut output: impl Write) -> Result<()> {
    ensure!(sprites_windows::supported(path), "Expected a sprite file");
    let icons = match sizes {
        [edge] if (1..=MAX_EDGE).contains(edge) => false,
        [large, small] if (1..=512).contains(large.max(small)) => true,
        _ => anyhow::bail!("Invalid preview request"),
    };
    let sprite = Sprite::load_checked(path, |file| {
        ensure!(sprites_windows::inspect(file)?.is_file(), "Expected a local file");
        Ok(())
    })?;
    for &edge in sizes.iter().filter(|&&edge| edge != 0) {
        let (width, height, pixels) = if let Some(image) = sprite.thumbnail(edge) {
            let (width, height) = image.dimensions();
            let mut pixels = image.into_raw();
            for pixel in pixels.chunks_exact_mut(4) {
                pixel.swap(0, 2);
            }
            (width, height, pixels)
        } else {
            ensure!(icons, "No complete pose fits");
            let (side, pixels) = crate::icon::badge(&sprite, path, edge as usize);
            ensure!(side <= edge as usize, "No portrait fits");
            (side as u32, side as u32, pixels.into_iter().flat_map(u32::to_le_bytes).collect())
        };
        output.write_all(&width.to_le_bytes())?;
        output.write_all(&height.to_le_bytes())?;
        output.write_all(&pixels)?;
    }
    Ok(())
}

pub(super) fn frames(path: &Path, sizes: &[u32]) -> Result<Vec<Frame>> {
    let bytes = request(path, sizes)?;
    let mut input = bytes.as_slice();
    let frames = sizes.iter().filter(|&&edge| edge != 0).map(|&edge| Frame::read(&mut input, edge)).collect::<Result<_>>()?;
    ensure!(input.is_empty(), "Unexpected preview data");
    Ok(frames)
}

#[cfg(test)]
fn request(path: &Path, sizes: &[u32]) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    render(path, sizes, &mut bytes)?;
    Ok(bytes)
}

#[cfg(not(test))]
fn request(path: &Path, sizes: &[u32]) -> Result<Vec<u8>> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use std::os::windows::io::AsRawHandle;
    use std::os::windows::process::CommandExt;
    use std::path::PathBuf;
    use std::process::{Command, Stdio};
    use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
    use windows_sys::Win32::System::LibraryLoader::*;
    use windows_sys::Win32::System::Threading::{CREATE_NO_WINDOW, WaitForSingleObject};

    // Resolve relative to this DLL, never Explorer's working directory or PATH.
    let mut module = std::ptr::null_mut();
    let flags = GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
    ensure!(unsafe { GetModuleHandleExW(flags, request as *const u16, &mut module) } != 0, "Missing module");
    let mut name = vec![0; 32768];
    let len = unsafe { GetModuleFileNameW(module, name.as_mut_ptr(), name.len() as u32) } as usize;
    ensure!(len > 0 && len < name.len(), "Missing module path");
    let helper = PathBuf::from(OsString::from_wide(&name[..len])).with_file_name("sprites-shell.exe");
    ensure!(sprites_windows::inspect(&helper)?.is_file(), "Missing preview helper");
    let mut child = Command::new(&helper)
        .arg("render")
        .arg(path)
        .args(sizes.iter().map(u32::to_string))
        .current_dir(helper.parent().context("Missing helper folder")?)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;

    // Drain the bounded pipe while waiting. A damaged pack or slow removable
    // drive must not hold the shell indefinitely.
    let pipe = child.stdout.take().context("Missing preview pipe")?;
    let max = sizes.iter().map(|edge| u64::from(8 + edge * edge * 4)).sum::<u64>();
    std::thread::scope(|scope| {
        let reader = std::thread::Builder::new().spawn_scoped(scope, move || {
            let mut bytes = Vec::new();
            pipe.take(max + 1).read_to_end(&mut bytes)?;
            std::io::Result::Ok(bytes)
        })?;
        if unsafe { WaitForSingleObject(child.as_raw_handle(), 5000) } != WAIT_OBJECT_0 {
            let _ = child.kill();
            anyhow::bail!("Preview helper timed out");
        }
        ensure!(child.wait()?.success(), "Preview helper failed");
        Ok(reader.join().ok().context("Preview pipe stopped")??)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_oversized_or_incomplete_previews_before_allocating_pixels() {
        for (size, bytes) in [(0u32, 0), (16, 1023), (17, 17 * 17 * 4), (u32::MAX, 0)] {
            let mut data = size.to_le_bytes().repeat(2);
            data.resize(8 + bytes, 0);
            assert!(Frame::read(&mut data.as_slice(), 16).is_err());
        }
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples/pip.spr");
        for sizes in [&[0u32][..], &[MAX_EDGE + 1], &[0, 0], &[16, 513], &[1, 2, 3]] {
            assert!(render(&path, sizes, std::io::sink()).is_err());
        }
    }
}
