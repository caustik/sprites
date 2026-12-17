//! Windows thumbnail and icon handlers. The DLL exports activation and lifetime checks only.

#![cfg(windows)]

mod icon;
pub mod registration;
mod source;
#[cfg(test)]
mod tests;

pub use source::render;
use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::{IClassFactory, IClassFactory_Impl, IPersist_Impl, IPersistFile, IPersistFile_Impl, STGM};
use windows::Win32::UI::Shell::{
    IExtractIconW, IExtractImage_Impl, IExtractImage2, IExtractImage2_Impl, SHStrDupW, WTS_E_FAILEDEXTRACTION,
};
use windows::core::{BOOL, GUID, HRESULT, HSTRING, IUnknown, Interface, PCWSTR, PWSTR, Ref, Result, implement};

const CLSID: GUID = GUID::from_u128(0xbdd2e7a5_2660_45cc_af15_a94f85c8c5a7);
static OBJECTS: AtomicUsize = AtomicUsize::new(0);
static LOCKS: AtomicUsize = AtomicUsize::new(0);

// Every factory and provider holds one reference until its final COM Release.
struct Lifetime;

impl Lifetime {
    fn acquire() -> Self {
        OBJECTS.fetch_add(1, Ordering::SeqCst);
        Self
    }
}

impl Drop for Lifetime {
    fn drop(&mut self) {
        OBJECTS.fetch_sub(1, Ordering::SeqCst);
    }
}

fn boundary<T>(action: impl FnOnce() -> Result<T>) -> Result<T> {
    catch_unwind(AssertUnwindSafe(action)).unwrap_or_else(|_| Err(E_UNEXPECTED.into()))
}

#[unsafe(no_mangle)]
extern "system" fn DllCanUnloadNow() -> HRESULT {
    if OBJECTS.load(Ordering::SeqCst) == 0 && LOCKS.load(Ordering::SeqCst) == 0 { S_OK } else { S_FALSE }
}

#[unsafe(no_mangle)]
unsafe extern "system" fn DllGetClassObject(class: *const GUID, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
    boundary(|| {
        unsafe { *out.as_mut().ok_or(E_POINTER)? = null_mut() };
        if class.is_null() || iid.is_null() {
            return Err(E_POINTER.into());
        }
        if unsafe { *class } != CLSID {
            return Err(CLASS_E_CLASSNOTAVAILABLE.into());
        }
        let factory: IClassFactory = Factory { _lifetime: Lifetime::acquire() }.into();
        unsafe { factory.query(iid, out).ok() }
    })
    .into()
}

#[implement(IClassFactory)]
struct Factory {
    _lifetime: Lifetime,
}

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(&self, outer: Ref<IUnknown>, iid: *const GUID, out: *mut *mut c_void) -> Result<()> {
        boundary(|| {
            unsafe { *out.as_mut().ok_or(E_POINTER)? = null_mut() };
            if iid.is_null() {
                return Err(E_POINTER.into());
            }
            if !outer.is_null() {
                return Err(CLASS_E_NOAGGREGATION.into());
            }
            let provider: IPersistFile = Provider { path: OnceLock::new(), edge: AtomicU32::new(0), _lifetime: Lifetime::acquire() }.into();
            unsafe { provider.query(iid, out).ok() }
        })
    }

    fn LockServer(&self, lock: BOOL) -> Result<()> {
        if lock.as_bool() {
            LOCKS.fetch_add(1, Ordering::SeqCst);
        } else {
            LOCKS.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1)).map_err(|_| E_UNEXPECTED)?;
        }
        Ok(())
    }
}

// IExtractImage receives the actual path through IPersistFile. The definition
// alone cannot locate a sheet referenced relative to its parent directory.
#[implement(IPersistFile, IExtractImage2, IExtractIconW)]
struct Provider {
    path: OnceLock<PathBuf>,
    edge: AtomicU32,
    _lifetime: Lifetime,
}

impl Provider_Impl {
    fn path(&self) -> Result<&Path> {
        self.path.get().map(PathBuf::as_path).ok_or_else(|| E_UNEXPECTED.into())
    }

    fn copy_path(&self, name: PWSTR, capacity: u32) -> Result<()> {
        if name.is_null() {
            return Err(E_POINTER.into());
        }
        let key = self.path()?.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
        if key.len() > capacity as usize {
            return Err(ERROR_INSUFFICIENT_BUFFER.into());
        }
        unsafe { name.0.copy_from_nonoverlapping(key.as_ptr(), key.len()) };
        Ok(())
    }
}

impl IPersist_Impl for Provider_Impl {
    fn GetClassID(&self) -> Result<GUID> {
        Ok(CLSID)
    }
}

impl IPersistFile_Impl for Provider_Impl {
    fn IsDirty(&self) -> HRESULT {
        S_FALSE
    }

    fn Load(&self, name: &PCWSTR, _: STGM) -> Result<()> {
        boundary(|| {
            if name.is_null() {
                return Err(E_POINTER.into());
            }
            let path = PathBuf::from(unsafe { name.to_hstring() }.to_os_string());
            if !sprites_windows::supported(&path) || !sprites_windows::local(&path) {
                return Err(STG_E_INVALIDNAME.into());
            }
            self.path.set(path).map_err(|_| HRESULT::from_win32(ERROR_ALREADY_INITIALIZED.0).into())
        })
    }

    fn Save(&self, _: &PCWSTR, _: BOOL) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn SaveCompleted(&self, _: &PCWSTR) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn GetCurFile(&self) -> Result<PWSTR> {
        boundary(|| unsafe { SHStrDupW(&HSTRING::from(self.path()?.as_os_str())) })
    }
}

impl IExtractImage_Impl for Provider_Impl {
    fn GetLocation(&self, name: PWSTR, capacity: u32, _: *mut u32, size: *const SIZE, _: u32, flags: *mut u32) -> Result<()> {
        boundary(|| {
            let size = unsafe { size.as_ref() }.ok_or(E_POINTER)?;
            let flags = unsafe { flags.as_mut() }.ok_or(E_POINTER)?;
            let edge = size.cx.min(size.cy);
            if edge <= 0 {
                return Err(E_INVALIDARG.into());
            }
            self.copy_path(name, capacity)?;
            self.edge.store((edge as u32).min(source::MAX_EDGE), Ordering::Relaxed);
            *flags = 0;
            Ok(())
        })
    }

    fn Extract(&self) -> Result<HBITMAP> {
        boundary(|| {
            let edge = self.edge.load(Ordering::Relaxed);
            if edge == 0 {
                return Err(E_UNEXPECTED.into());
            }
            let frames = source::frames(self.path()?, &[edge]).map_err(|_| WTS_E_FAILEDEXTRACTION)?;
            let image = &frames[0];
            // Leave small views at native size. For larger thumbnails expand
            // complete pixels directly into the DIB, after the helper transfer.
            let zoom = if edge >= 64 { edge / image.width.max(image.height) } else { 1 };
            let width = image.width * zoom;
            let height = image.height * zoom;
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width as i32,
                    biHeight: -(height as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            // The caller owns this top-down, premultiplied BGRA DIB on success.
            let mut bits = null_mut();
            let bitmap = unsafe { CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0)? };
            let pixels = unsafe { std::slice::from_raw_parts_mut(bits.cast::<[u8; 4]>(), (width * height) as usize) };
            let (source, _) = image.bgra.as_chunks::<4>();
            for (y, row) in pixels.chunks_exact_mut(width as usize).enumerate() {
                let start = y / zoom as usize * image.width as usize;
                for (block, pixel) in row.chunks_exact_mut(zoom as usize).zip(&source[start..]) {
                    block.fill(*pixel);
                }
            }
            Ok(bitmap)
        })
    }
}

impl IExtractImage2_Impl for Provider_Impl {
    fn GetDateStamp(&self) -> Result<FILETIME> {
        use std::os::windows::fs::MetadataExt;
        boundary(|| {
            let time = sprites_windows::inspect(self.path()?).map_err(|_| E_FAIL)?.last_write_time();
            Ok(FILETIME { dwLowDateTime: time as u32, dwHighDateTime: (time >> 32) as u32 })
        })
    }
}
