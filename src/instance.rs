//! Keep one primary Codex Lite window per app-data profile.
use super::*;
use std::{
    fs::{File, OpenOptions},
    hash::{DefaultHasher, Hash, Hasher},
    io,
    os::windows::fs::OpenOptionsExt,
    path::Path,
    time::Duration,
};

pub const ACTIVATE: u32 = WM_APP + 93;
const LOCK_FILE: &str = "codex-lite.instance-lock";

pub struct Primary {
    _lock: File,
    property: Vec<u16>,
}

impl Primary {
    pub unsafe fn publish(&self, window: H) {
        SetPropW(window, self.property.as_ptr(), 1);
    }
}

fn lock(profile: &Path) -> io::Result<Option<File>> {
    match OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .share_mode(0)
        .open(profile.join(LOCK_FILE))
    {
        Ok(file) => Ok(Some(file)),
        Err(error) if matches!(error.raw_os_error(), Some(32 | 33)) => Ok(None),
        Err(error) => Err(error),
    }
}

pub unsafe fn enter(minimized: bool, analytics: bool) -> io::Result<Option<Primary>> {
    let profile = paths::data_dir()?.canonicalize()?;
    let mut hash = DefaultHasher::new();
    profile.to_string_lossy().to_lowercase().hash(&mut hash);
    let property = wide(&format!("CodexLitePrimary-{:016x}", hash.finish()));
    if let Some(file) = lock(&profile)? {
        return Ok(Some(Primary {
            _lock: file,
            property,
        }));
    }
    if !minimized || analytics {
        let class = wide("CodexLiteWindow");
        // The primary may still be creating its window after taking the lock.
        for _ in 0..40 {
            let mut previous = 0;
            loop {
                let window = FindWindowExW(0, previous, class.as_ptr(), std::ptr::null());
                if window == 0 {
                    break;
                }
                if GetPropW(window, property.as_ptr()) != 0 {
                    if PostMessageW(window, ACTIVATE, analytics as usize, 0) != 0 {
                        return Ok(None);
                    }
                    break;
                }
                previous = window;
            }
            std::thread::sleep(Duration::from_millis(40));
        }
    }
    Ok(None)
}

#[cfg(test)]
#[test]
fn primary_lock_is_exclusive_and_released_on_exit() -> io::Result<()> {
    let id = unsafe { windows::Win32::System::Com::CoCreateGuid() }.map_err(io::Error::other)?;
    let profile = paths::data_dir()?.join(format!("instance-test-{id:?}"));
    std::fs::create_dir(&profile)?;
    let owner = lock(&profile)?.expect("first launch owns the lock");
    assert!(lock(&profile)?.is_none());
    drop(owner);
    assert!(lock(&profile)?.is_some());
    std::fs::remove_file(profile.join(LOCK_FILE))?;
    std::fs::remove_dir(profile)
}
