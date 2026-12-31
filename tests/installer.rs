//! Run the staged test executable beside the payload. Never execute the distributable installer.
#![cfg(windows)]

use anyhow::{Context, Result, ensure};
use std::fs::{self, File};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, HANDLE};
use windows::Win32::System::Com::*;
use windows::Win32::System::JobObjects::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::{CREATE_NO_WINDOW, GetCurrentProcess};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
use windows::core::{HSTRING, Interface, Owned};

const APP: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Caustik.Sprites";
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const STARTUP: &str = "Caustik.Sprites";
const VERSION: &str = env!("CARGO_PKG_VERSION");

struct Trial<'a> {
    root: &'a Path,
}

impl Trial<'_> {
    // Close the process-private hive before each installer process opens it.
    fn hive(&self) -> Result<Owned<HKEY>> {
        let path = HSTRING::from(self.root.join("user.dat").as_os_str());
        let mut key = HKEY::default();
        unsafe {
            RegLoadAppKeyW(&path, &mut key, KEY_ALL_ACCESS.0, REG_PROCESS_APPKEY, None).ok()?;
            Ok(Owned::new(key))
        }
    }

    fn set(&self, key: &str, name: &str, text: &str) -> Result<()> {
        let data = HSTRING::from(text);
        let size = ((data.len() + 1) * 2) as u32;
        unsafe {
            RegSetKeyValueW(*self.hive()?, &HSTRING::from(key), &HSTRING::from(name), REG_SZ.0, Some(data.as_ptr().cast()), size).ok()?;
        }
        Ok(())
    }

    fn get(&self, key: &str, name: &str) -> Result<Option<String>> {
        let mut data = [0u16; 2048];
        let mut size = size_of_val(&data) as u32;
        let status = unsafe {
            RegGetValueW(
                *self.hive()?,
                &HSTRING::from(key),
                &HSTRING::from(name),
                RRF_RT_REG_SZ,
                None,
                Some(data.as_mut_ptr().cast()),
                Some(&mut size),
            )
        };
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        status.ok()?;
        Ok(Some(String::from_utf16(&data[..size as usize / 2 - 1])?))
    }

    fn build(&self, payload: &Path, version: &str) -> Result<PathBuf> {
        let setup = self.root.join(format!("Trial-{version}.exe"));
        let result = Command::new("makensis.exe")
            .args(["/V2", "/WX"])
            .arg(format!("/DVERSION={version}"))
            .arg(format!("/DPAYLOAD={}", payload.display()))
            .arg(format!("/DTEST_ROOT={}", self.root.display()))
            .arg(format!("/DOUTPUT={}", setup.display()))
            .arg("installer/sprites.nsi")
            .status()?;
        ensure!(result.success(), "NSIS trial compilation failed: {result}");
        Ok(setup)
    }
}

fn run(exe: &Path, options: &[&str], expected: i32) -> Result<()> {
    let status = Command::new(exe).arg("/S").args(options).creation_flags(CREATE_NO_WINDOW.0).status()?;
    ensure!(status.code() == Some(expected), "{} {options:?} returned {status}, expected {expected}", exe.display());
    Ok(())
}

// NSIS relaunches the uninstaller from a temporary copy. Wait for its children as well as the original process.
fn uninstall(job: HANDLE, exe: &Path) -> Result<()> {
    run(exe, &[], 0)?;
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let mut info = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
        unsafe {
            QueryInformationJobObject(
                Some(job),
                JobObjectBasicAccountingInformation,
                (&raw mut info).cast(),
                size_of_val(&info) as u32,
                None,
            )?;
        }
        if info.ActiveProcesses == 1 {
            return Ok(());
        }
        ensure!(Instant::now() < deadline, "Uninstaller did not exit");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn shortcut(path: &Path, replacement: Option<&Path>) -> Result<PathBuf> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        let file: IPersistFile = link.cast()?;
        let name = HSTRING::from(path.as_os_str());
        file.Load(&name, STGM_READ)?;
        if let Some(target) = replacement {
            link.SetPath(&HSTRING::from(target.as_os_str()))?;
            file.Save(&name, true)?;
        }
        let mut target = [0u16; 1024];
        link.GetPath(&mut target, std::ptr::null_mut(), 0)?;
        let len = target.iter().position(|&c| c == 0).context("Truncated shortcut target")?;
        Ok(PathBuf::from(String::from_utf16(&target[..len])?))
    }
}

#[test]
#[ignore = "requires the staged installer payload and NSIS"]
fn installer() -> Result<()> {
    let binary = std::env::current_exe()?;
    let staging = binary.parent().unwrap();
    let payload = staging.join("payload");
    let root = tempfile::Builder::new().prefix("Trial 星 ").tempdir_in(staging)?;
    let trial = Trial { root: root.path() };
    let job = unsafe {
        let job = Owned::new(CreateJobObjectW(None, None)?);
        AssignProcessToJobObject(*job, GetCurrentProcess())?;
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        job
    };
    let result = exercise(&trial, &payload, *job);
    unsafe { CoUninitialize() };
    result?;
    root.close()?;
    Ok(())
}

fn exercise(trial: &Trial, payload: &Path, job: HANDLE) -> Result<()> {
    let folder = trial.root.join(r"Programs\Sprites");
    let menu = trial.root.join("Start Menu");
    let link = menu.join("Sprites.lnk");
    let exe = folder.join("sprites.exe");
    let remove = folder.join("Uninstall.exe");
    let settings = trial.root.join("Sprites/settings.json");
    let startup = format!("\"{}\"", exe.display());
    fs::create_dir_all(&menu)?;
    let previous = trial.build(payload, "0.0.0")?;
    // The trial must refuse to run unless it sees our marker inside the disposable hive.
    run(&previous, &[], 9)?;
    trial.set("Test", "Profile", trial.root.to_str().context("Invalid test path")?)?;
    fs::create_dir_all(&folder)?;
    fs::write(&exe, "another copy")?;
    run(&previous, &[], 2)?;
    assert_eq!(fs::read_to_string(&exe)?, "another copy");
    fs::remove_file(&exe)?;
    run(&previous, &[], 0)?;
    assert!(!settings.exists());
    assert_eq!(trial.get(APP, "InstallLocation")?.as_deref(), folder.to_str());
    assert_eq!(trial.get(APP, "UninstallString")?, Some(format!("\"{}\"", remove.display())));
    assert_eq!(trial.get(APP, "DisplayVersion")?.as_deref(), Some("0.0.0"));
    assert_eq!(trial.get(RUN, STARTUP)?, None);
    for file in ["sprites.exe", "sprites-shell.exe", "sprites_thumbnails.dll", "Notices.txt"] {
        ensure!(fs::read(folder.join(file))? == fs::read(payload.join(file))?, "Wrong installed file: {file}");
    }
    assert_eq!(shortcut(&link, None)?, exe);
    // A silent upgrade leaves an existing choice alone, even with other setup switches.
    fs::create_dir_all(settings.parent().unwrap())?;
    let online = r#"{"online":true,"gravity":"off","other":37}"#;
    fs::write(&settings, online)?;
    run(&previous, &["/STARTUP=1"], 0)?;
    assert_eq!(fs::read_to_string(&settings)?, online);
    assert_eq!(trial.get(RUN, STARTUP)?.as_ref(), Some(&startup));

    let setup = trial.build(payload, VERSION)?;
    let personal = folder.join("personal.spr");
    fs::write(&personal, "untouched")?;
    fs::write(&exe, "old version")?;
    let lock = File::options().read(true).share_mode(0).open(folder.join("sprites_thumbnails.dll"))?;
    run(&setup, &[], 2)?;
    assert_eq!(fs::read_to_string(&exe)?, "old version");
    drop(lock);

    // Block shortcut creation after the files have been swapped to exercise rollback.
    let original = fs::read(&remove)?;
    fs::remove_file(&link)?;
    fs::remove_dir(&menu)?;
    fs::write(&menu, "blocked")?;
    run(&setup, &[], 2)?;
    assert_eq!(fs::read_to_string(&exe)?, "old version");
    ensure!(fs::read(&remove)? == original, "Uninstaller was not restored");
    fs::remove_file(&menu)?;
    fs::create_dir(&menu)?;
    run(&setup, &[], 0)?;
    ensure!(fs::read(&exe)? == fs::read(payload.join("sprites.exe"))?, "Upgrade did not refresh Sprites");
    assert_eq!(trial.get(APP, "DisplayVersion")?.as_deref(), Some(VERSION));
    assert_eq!(trial.get(RUN, STARTUP)?.as_ref(), Some(&startup));
    assert_eq!(fs::read_to_string(&settings)?, online);
    run(&previous, &[], 2)?;
    let offline = r#"{"online":false,"other":37}"#;
    fs::write(&settings, offline)?;
    run(&setup, &["/STARTUP=0"], 0)?;
    assert_eq!(fs::read_to_string(&settings)?, offline);
    assert_eq!(trial.get(RUN, STARTUP)?, None);
    run(&setup, &["/STARTUP=1"], 0)?;
    uninstall(job, &remove)?;
    assert_eq!(trial.get(APP, "DisplayName")?, None);
    assert_eq!(trial.get(RUN, STARTUP)?, None);
    assert!(!link.exists());
    assert_eq!(fs::read_to_string(&personal)?, "untouched");
    assert_eq!(fs::read_dir(&folder)?.count(), 1);

    run(&setup, &[], 0)?;
    trial.set(RUN, STARTUP, "another copy")?;
    shortcut(&link, Some(&setup))?;
    run(&setup, &[], 0)?;
    uninstall(job, &remove)?;
    assert_eq!(trial.get(RUN, STARTUP)?.as_deref(), Some("another copy"));
    assert_eq!(shortcut(&link, None)?, setup);
    assert!(!exe.exists());
    assert_eq!(fs::read_to_string(&settings)?, offline);
    Ok(())
}
