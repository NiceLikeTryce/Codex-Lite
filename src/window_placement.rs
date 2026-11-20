use super::*;
use std::{cell::Cell, fs, io, path::PathBuf};

pub const STARTUP_RAISE_TIMER: usize = 0x4c54;
const STARTUP_RAISE_MS: u32 = 500;
const Z_ORDER_ONLY: u32 = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;

thread_local! {
    static STARTUP_RAISE: Cell<H> = const { Cell::new(0) };
}

pub unsafe fn show_on_launch(window: H, command: i32, foreground: bool) {
    ShowWindow(window, command);
    if !foreground || IsIconic(window) != 0 {
        return;
    }
    if GetWindowLongPtrW(window, GWL_EXSTYLE) & WS_EX_TOPMOST as isize == 0
        && SetTimer(window, STARTUP_RAISE_TIMER, STARTUP_RAISE_MS, None) != 0
    {
        // Keep the first paint above existing windows, then return to the normal Z order.
        STARTUP_RAISE.set(window);
        if SetWindowPos(window, HWND_TOPMOST, 0, 0, 0, 0, Z_ORDER_ONLY) == 0 {
            STARTUP_RAISE.set(0);
            KillTimer(window, STARTUP_RAISE_TIMER);
        }
    }
    SetForegroundWindow(window);
}

pub unsafe fn finish_launch_raise(window: H) {
    if STARTUP_RAISE.get() == window {
        STARTUP_RAISE.set(0);
        KillTimer(window, STARTUP_RAISE_TIMER);
        SetWindowPos(window, HWND_NOTOPMOST, 0, 0, 0, 0, Z_ORDER_ONLY);
    }
}

fn path() -> io::Result<PathBuf> {
    paths::data_dir().map(|dir| dir.join("window-placement.json"))
}

pub unsafe fn capture(window: H) -> Option<Value> {
    let mut placement = WINDOWPLACEMENT {
        length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
        ..zeroed()
    };
    if GetWindowPlacement(window, &mut placement) == 0 {
        return None;
    }
    let bounds = placement.rcNormalPosition;
    let maximized = placement.showCmd == SW_SHOWMAXIMIZED as u32
        || IsZoomed(window) != 0
        || (IsIconic(window) != 0 && placement.flags & WPF_RESTORETOMAXIMIZED != 0);
    let mut data = json!({
        "normal": [bounds.left, bounds.top, bounds.right, bounds.bottom],
        "maximized": maximized,
    });
    let mut screen: RECT = zeroed();
    if !maximized && IsIconic(window) == 0 && GetWindowRect(window, &mut screen) != 0 {
        data["screen"] = json!([screen.left, screen.top, screen.right, screen.bottom]);
    }
    Some(data)
}

pub unsafe fn save(window: H) {
    let Some(data) = capture(window) else {
        return;
    };
    if let Ok(path) = path() {
        let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
        if fs::write(&temporary, data.to_string()).is_ok() && fs::rename(&temporary, path).is_err()
        {
            let _ = fs::remove_file(temporary);
        }
    }
}

fn rectangle(value: &Value) -> Option<RECT> {
    let values = value.as_array().filter(|list| list.len() == 4)?;
    let coord = |i: usize| i32::try_from(values[i].as_i64()?).ok();
    let rect = RECT {
        left: coord(0)?,
        top: coord(1)?,
        right: coord(2)?,
        bottom: coord(3)?,
    };
    let width = rect.right.checked_sub(rect.left)?;
    let height = rect.bottom.checked_sub(rect.top)?;
    ((300..=32000).contains(&width) && (200..=32000).contains(&height)).then_some(rect)
}

fn bounds(saved: &Value) -> Option<RECT> {
    rectangle(&saved["normal"])
}

pub unsafe fn restore(window: H, minimize: bool, restart: Option<&Value>) -> i32 {
    let default = if minimize {
        SW_SHOWMINNOACTIVE
    } else {
        SW_SHOWNORMAL
    };
    if let Some(screen) = restart.and_then(|value| rectangle(&value["screen"])) {
        if MonitorFromRect(&screen, MONITOR_DEFAULTTONULL) != 0
            && SetWindowPos(
                window,
                0,
                screen.left,
                screen.top,
                screen.right - screen.left,
                screen.bottom - screen.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            ) != 0
        {
            return default;
        }
    }
    let Some(saved) = restart
        .filter(|saved| bounds(saved).is_some())
        .cloned()
        .or_else(|| {
            path()
                .ok()
                .and_then(|file| fs::read(file).ok())
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        })
    else {
        return default;
    };
    let Some(mut rect) = bounds(&saved) else {
        return default;
    };
    let monitor = MonitorFromRect(&rect, MONITOR_DEFAULTTONEAREST);
    let mut screen: MONITORINFO = zeroed();
    screen.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
    if monitor != 0 && GetMonitorInfoW(monitor, &mut screen) != 0 {
        let work = screen.rcWork;
        let overlap = work
            .right
            .min(rect.right)
            .saturating_sub(work.left.max(rect.left));
        if overlap < 80 || rect.top < work.top - 32 || rect.top > work.bottom - 48 {
            let width = (rect.right - rect.left).min(work.right - work.left);
            let height = (rect.bottom - rect.top).min(work.bottom - work.top);
            let left = rect.left.clamp(work.left, work.right - width);
            let top = rect.top.clamp(work.top, work.bottom - height);
            rect = RECT {
                left,
                top,
                right: left + width,
                bottom: top + height,
            };
        }
    }
    let maximized = saved["maximized"] == true;
    let state = WINDOWPLACEMENT {
        length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
        flags: if minimize && maximized {
            WPF_RESTORETOMAXIMIZED
        } else {
            0
        },
        showCmd: SW_HIDE as u32,
        rcNormalPosition: rect,
        ..zeroed()
    };
    if SetWindowPlacement(window, &state) == 0 {
        return default;
    }
    if !minimize && maximized {
        SW_SHOWMAXIMIZED
    } else {
        default
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn saved_placement_requires_a_usable_rectangle() {
        assert!(bounds(&json!({"normal":[100,200,1000,900]})).is_some());
        assert!(bounds(&json!({"normal":[500,500,100,100]})).is_none());
        assert!(bounds(&json!({"normal":[-2147483648,0,2147483647,600]})).is_none());
    }

    #[test]
    fn startup_raise_is_temporary_and_minimized_launches_stay_minimized() {
        unsafe {
            let window = CreateWindowExW(
                0,
                wide("STATIC").as_ptr(),
                std::ptr::null(),
                WS_OVERLAPPEDWINDOW,
                60,
                80,
                804,
                611,
                0,
                0,
                GetModuleHandleW(std::ptr::null()),
                std::ptr::null(),
            );
            assert_ne!(window, 0);
            let topmost = || GetWindowLongPtrW(window, GWL_EXSTYLE) & WS_EX_TOPMOST as isize != 0;
            show_on_launch(window, SW_SHOWNORMAL, true);
            assert!(IsWindowVisible(window) != 0 && topmost());
            finish_launch_raise(window);
            assert!(!topmost());
            show_on_launch(window, SW_SHOWMINNOACTIVE, false);
            assert!(IsIconic(window) != 0 && !topmost());
            DestroyWindow(window);
        }
    }

    #[test]
    fn restart_snapshot_restores_the_exact_screen_rectangle() {
        unsafe {
            let create = |x, y, width, height| {
                CreateWindowExW(
                    0,
                    wide("STATIC").as_ptr(),
                    std::ptr::null(),
                    WS_OVERLAPPEDWINDOW,
                    x,
                    y,
                    width,
                    height,
                    0,
                    0,
                    GetModuleHandleW(std::ptr::null()),
                    std::ptr::null(),
                )
            };
            let first = create(63, 82, 804, 611);
            let reopened = create(0, 0, 620, 435);
            assert!(first != 0 && reopened != 0);
            let snapshot = capture(first).expect("saved window rectangle");
            let restored = restore(reopened, false, Some(&snapshot));
            assert_eq!(restored, SW_SHOWNORMAL);
            let mut actual: RECT = zeroed();
            assert_ne!(GetWindowRect(reopened, &mut actual), 0);
            assert_eq!(
                (actual.left, actual.top, actual.right, actual.bottom),
                (63, 82, 867, 693)
            );
            DestroyWindow(first);
            DestroyWindow(reopened);
        }
    }
}
