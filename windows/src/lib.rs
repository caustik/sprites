//! Windows services shared by the desktop and Explorer. The portable
//! sprite decoder has no dependency on Windows or the shell.

#![cfg(windows)]

pub mod icon;
mod portrait;

use anyhow::{Context, Result, ensure};
use std::fs::Metadata;
use std::os::windows::fs::MetadataExt;
use std::path::{Component, Path, Prefix};
use windows_sys::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_REPARSE_POINT, GetDriveTypeW};
use windows_sys::Win32::System::WindowsProgramming::{DRIVE_CDROM, DRIVE_FIXED, DRIVE_RAMDISK, DRIVE_REMOVABLE};

/// Parse an absolute drive path without probing the drive. Saved folders may be disconnected.
pub fn drive(path: &Path) -> Option<u8> {
    let Component::Prefix(prefix) = path.components().next()? else { return None };
    let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = prefix.kind() else { return None };
    if !path.is_absolute()
        || path
            .components()
            .any(|c| matches!(c, Component::ParentDir) || matches!(c, Component::Normal(s) if s.as_encoded_bytes().contains(&b':')))
    {
        return None;
    }
    Some(letter)
}

/// Only accept local drives. A drive letter can also refer to a network share.
pub fn local(path: &Path) -> bool {
    let Some(letter) = drive(path) else { return false };
    let root = [letter as u16, b':' as u16, b'\\' as u16, 0];
    matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, DRIVE_FIXED | DRIVE_REMOVABLE | DRIVE_CDROM | DRIVE_RAMDISK)
}

/// Both playable packs and spawn definitions can be opened directly.
pub fn supported(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("spr") || ext.eq_ignore_ascii_case("spi"))
}

/// A directory walk may descend into this entry without following a reparse point.
pub fn accessible(metadata: &Metadata) -> bool {
    metadata.file_attributes() & (FILE_ATTRIBUTE_OFFLINE | FILE_ATTRIBUTE_REPARSE_POINT) == 0
}

/// Inspect from the drive down so we stop at a junction before following it.
pub fn inspect(path: &Path) -> Result<Metadata> {
    ensure!(local(path), "Choose a local file or folder");
    let check = |part: &Path| -> Result<_> {
        let metadata = part.symlink_metadata().with_context(|| format!("Could not open {}", part.display()))?;
        ensure!(accessible(&metadata), "Offline files and links are unavailable");
        Ok(metadata)
    };
    for dir in path.ancestors().skip(1).collect::<Vec<_>>().into_iter().rev() {
        check(dir)?;
    }
    check(path)
}
