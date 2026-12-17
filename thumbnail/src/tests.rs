use super::*;
use sprites::Sprite;
use std::fs;
use std::path::{Path, PathBuf};
use windows::Win32::System::Com::STGM_READ;
use windows::Win32::UI::Shell::IExtractImage;
use windows::core::w;

#[test]
fn shell_icons_use_the_loaded_unicode_path_and_validate_output_sizes() {
    use windows::Win32::System::Com::{CoTaskMemFree, IPersistFile};
    use windows::Win32::UI::Shell::{GIL_ASYNC, GIL_DEFAULTICON, GIL_DONTCACHE, GIL_NOTFILENAME, GIL_PERINSTANCE, IExtractIconW};
    use windows::Win32::UI::WindowsAndMessaging::HICON;
    let name = w!(r"C:\Icons\Étoile 星.spr");
    let mut output = [0u16; 128];
    let mut flags = 0;
    let mut index = -1;
    unsafe {
        let handler: IExtractIconW = factory().CreateInstance(None).unwrap();
        let file: IPersistFile = handler.cast().unwrap();
        assert_eq!(file.GetClassID().unwrap(), CLSID);
        assert!(file.Load(w!(r"\\remote\test.spr"), STGM_READ).is_err());
        file.Load(name, STGM_READ).unwrap();
        let current = file.GetCurFile().unwrap();
        assert_eq!(name.as_wide(), current.as_wide());
        CoTaskMemFree(Some(current.0.cast()));
        // The Rust wrapper treats S_FALSE and S_OK alike. The Shell needs the distinction.
        let locate = handler.vtable().GetIconLocation;
        let fallback =
            locate(handler.as_raw(), GIL_ASYNC | GIL_DEFAULTICON, PWSTR(output.as_mut_ptr()), output.len() as u32, &mut index, &mut flags);
        assert_eq!(fallback, S_FALSE);
        assert!(handler.GetIconLocation(GIL_ASYNC, &mut output, &mut index, &mut flags).is_err());
        assert!(handler.GetIconLocation(0, &mut output[..name.len()], &mut index, &mut flags).is_err());
        handler.GetIconLocation(0, &mut output, &mut index, &mut flags).unwrap();
        assert_eq!(PCWSTR(output.as_ptr()).as_wide(), name.as_wide());
        assert_eq!(index, 0);
        assert_eq!(flags & GIL_DONTCACHE, 0);
        assert_eq!(flags & (GIL_NOTFILENAME | GIL_PERINSTANCE), GIL_NOTFILENAME | GIL_PERINSTANCE);
        let mut large = HICON(std::ptr::dangling_mut());
        let mut small = HICON(std::ptr::dangling_mut());
        assert!(handler.Extract(name, 0, Some(&mut large), Some(&mut small), 32 | (1024 << 16)).is_err());
        assert!(large.is_invalid() && small.is_invalid());
    }
}

fn factory() -> IClassFactory {
    let mut ptr = null_mut();
    unsafe {
        DllGetClassObject(&CLSID, &IClassFactory::IID, &mut ptr).unwrap();
        IClassFactory::from_raw(ptr)
    }
}

fn example(name: &str) -> PathBuf {
    std::path::absolute(Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples").join(name)).unwrap()
}

fn file(path: &Path) -> IExtractImage {
    unsafe {
        let file: IPersistFile = factory().CreateInstance(None).unwrap();
        file.Load(&HSTRING::from(path.as_os_str()), STGM_READ).unwrap();
        file.cast().unwrap()
    }
}

fn location(provider: &IExtractImage, edge: i32) -> Result<PathBuf> {
    let mut buffer = [0u16; 1024];
    let size = SIZE { cx: edge, cy: edge };
    let mut flags = 0;
    unsafe {
        provider.GetLocation(&mut buffer, null_mut(), &size, 32, &mut flags)?;
        Ok(PCWSTR(buffer.as_ptr()).to_hstring().to_os_string().into())
    }
}

fn unavailable(provider: &IExtractImage, edge: i32) {
    location(provider, edge).unwrap();
    assert_eq!(unsafe { provider.Extract() }.unwrap_err().code(), WTS_E_FAILEDEXTRACTION);
}

fn pixels(provider: &IExtractImage, size: u32, zoom: u32, expected: &Sprite) {
    location(provider, size as i32).unwrap();
    let bitmap = unsafe { provider.Extract().unwrap() };
    let mut dib = DIBSECTION::default();
    let len = size_of::<DIBSECTION>() as i32;
    unsafe {
        assert_eq!(GetObjectW(bitmap.into(), len, Some((&raw mut dib).cast())), len);
    }
    let image = expected.thumbnail(size).unwrap();
    assert_eq!(dib.dsBm.bmBitsPixel, 32);
    assert_eq!((dib.dsBm.bmWidth, dib.dsBm.bmHeight), ((image.width() * zoom) as i32, (image.height() * zoom) as i32));
    let data = unsafe { std::slice::from_raw_parts(dib.dsBm.bmBits.cast::<[u8; 4]>(), (image.len() / 4) * (zoom * zoom) as usize) };
    for (i, bgra) in data.iter().enumerate() {
        let x = (i as u32 % (image.width() * zoom)) / zoom;
        let y = (i as u32 / (image.width() * zoom)) / zoom;
        let [r, g, b, a] = image.get_pixel(x, y).0;
        assert_eq!(*bgra, [b, g, r, a]);
    }
    assert!(unsafe { DeleteObject(bitmap.into()) }.as_bool());
}

#[test]
fn full_paths_and_whole_pixels_for_characters_and_effects() {
    use std::os::windows::fs::MetadataExt;
    for (name, large, extra_large) in [("pip.spr", 2, 7), ("glint.spr", 4, 11), ("wisp.spr", 3, 9), ("wish.spi", 5, 13)] {
        let path = example(name);
        let sprite = Sprite::load(&path).unwrap();
        let provider = file(&path);
        let stamp = unsafe { provider.cast::<IExtractImage2>().unwrap().GetDateStamp().unwrap() };
        let ticks = (u64::from(stamp.dwHighDateTime) << 32) | u64::from(stamp.dwLowDateTime);
        assert_eq!(ticks, path.metadata().unwrap().last_write_time());
        assert!(unsafe { provider.Extract() }.is_err());
        assert!(location(&provider, 0).is_err());
        assert_eq!(location(&provider, 32).unwrap(), path);
        unavailable(&provider, 1);
        pixels(&provider, 32, 1, &sprite);
        pixels(&provider, 48, 1, &sprite);
        pixels(&provider, 96, large, &sprite);
        pixels(&provider, 256, extra_large, &sprite);
    }
}

#[test]
fn unsupported_inputs_never_fall_back_to_the_process_directory() {
    let init: IPersistFile = unsafe { factory().CreateInstance(None).unwrap() };
    for path in [w!("pip.spr"), w!(r"\\server\other\pip.spr"), w!(r"C:\pip.png"), w!(r"C:\folder\..\pip.spr")] {
        assert!(unsafe { init.Load(path, STGM_READ) }.is_err());
    }
    let path = example("pip.spr");
    unsafe { init.Load(&HSTRING::from(path.as_os_str()), STGM_READ).unwrap() };
    let error = unsafe { init.Load(w!(r"C:\other.spi"), STGM_READ) }.unwrap_err();
    assert_eq!(error.code(), HRESULT::from_win32(ERROR_ALREADY_INITIALIZED.0));
    pixels(&init.cast().unwrap(), 48, 1, &Sprite::load(path).unwrap());
}

#[test]
fn identical_definitions_resolve_their_own_sheets_and_icons_without_a_library() {
    let home = tempfile::tempdir().unwrap();
    let mut previews = Vec::new();
    for sheet in ["pip.png", "lights.png"] {
        let dir = home.path().join(sheet);
        fs::create_dir_all(dir.join("images")).unwrap();
        let path = dir.join("Étoile 星.spr");
        fs::write(&path, br#"{"SPRITE_STATE_DEFAULT":{"uri":"images\\sheet.png","cropW":"40","cropH":"35"}}"#).unwrap();
        fs::copy(example(sheet), dir.join("images/sheet.png")).unwrap();
        let provider = file(&path);
        assert_eq!(location(&provider, 96).unwrap(), path);
        pixels(&provider, 48, 1, &Sprite::load(&path).unwrap());
        let frames = source::frames(&path, &[96, 16]).unwrap();
        previews.push(frames);
    }
    for (first, second) in previews[0].iter().zip(&previews[1]) {
        assert_ne!(first.bgra, second.bgra);
    }
}

#[test]
fn icon_pairs_and_individual_slots_choose_the_same_native_images() {
    use std::collections::HashSet;
    use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, HICON};
    let mut badges = HashSet::new();
    for name in ["pip.spr", "glint.spr", "wisp.spr", "wish.spi"] {
        let path = example(name);
        let handler: IExtractIconW = file(&path).cast().unwrap();
        let mut large = HICON::default();
        let mut small = HICON::default();
        unsafe {
            handler.Extract(PCWSTR::null(), 0, Some(&mut large), Some(&mut small), 32 | (16 << 16)).unwrap();
            DestroyIcon(large).unwrap();
            DestroyIcon(small).unwrap();
            handler.Extract(PCWSTR::null(), 0, None, Some(&mut small), 16 << 16).unwrap();
            DestroyIcon(small).unwrap();
        }
        let pair = source::frames(&path, &[32, 16]).unwrap();
        assert_eq!(pair[1].bgra, source::frames(&path, &[0, 16]).unwrap()[0].bgra);
        assert_eq!(pair[0].bgra, source::frames(&path, &[32, 0]).unwrap()[0].bgra);
        assert!(badges.insert(pair[1].bgra.clone()));
    }
}

#[test]
fn missing_or_malformed_art_falls_back_without_holding_the_pack_open() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Étoile 星.SPI");
    fs::write(&path, b"{").unwrap();
    unavailable(&file(&path), 96);
    fs::copy(example("wish.spi"), &path).unwrap();
    let provider = file(&path);
    unavailable(&provider, 96);
    fs::copy(example("lights.png"), dir.path().join("lights.png")).unwrap();
    pixels(&provider, 48, 1, &Sprite::load(&path).unwrap());
    fs::remove_file(path).unwrap();
    unavailable(&provider, 96);
}
