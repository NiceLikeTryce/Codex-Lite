use super::*;
use std::path::{Component, PathBuf};
use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTimeEx};

pub fn compact(path: &str) -> String {
    let path = Path::new(path);
    let mut root = PathBuf::new();
    let mut parts = Vec::new();
    for part in path.components() {
        match part {
            Component::Prefix(_) | Component::RootDir => root.push(part.as_os_str()),
            _ => parts.push(part.as_os_str()),
        }
    }
    if parts.len() > 2 {
        root.push("..");
    }
    for part in parts.iter().skip(parts.len().saturating_sub(2)) {
        root.push(part);
    }
    root.display().to_string()
}

pub fn days_left(end: i64, now: i64) -> String {
    let days = (end.saturating_sub(now).max(0) as u64).div_ceil(86400);
    format!(" ({days} {})", if days == 1 { "Day" } else { "Days" })
}
fn local_time(seconds: i64) -> Option<SYSTEMTIME> {
    let ticks = u64::try_from(seconds.checked_add(11644473600)?)
        .ok()?
        .checked_mul(10000000)?;
    unsafe {
        let file = FILETIME {
            dwLowDateTime: ticks as u32,
            dwHighDateTime: (ticks >> 32) as u32,
        };
        let (mut utc, mut local): (SYSTEMTIME, SYSTEMTIME) = (zeroed(), zeroed());
        (FileTimeToSystemTime(&file, &mut utc) != 0
            && SystemTimeToTzSpecificLocalTimeEx(std::ptr::null(), &utc, &mut local) != 0)
            .then_some(local)
    }
}

pub fn date(seconds: i64) -> Option<String> {
    let local = local_time(seconds)?;
    Some(format!(
        "{:04}-{:02}-{:02}",
        local.wYear, local.wMonth, local.wDay
    ))
}

pub fn reset_text(seconds: Option<i64>) -> String {
    limit_reset_text(seconds, "Weekly usage")
}

pub fn limit_reset_text(seconds: Option<i64>, label: &str) -> String {
    let Some(local) = seconds.and_then(local_time) else {
        return format!("{label} reset time unavailable");
    };
    let months = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    format!(
        "{label} resets {} {}, {} at {}:{:02} {} (local time)",
        months[local.wMonth as usize - 1],
        local.wDay,
        local.wYear,
        (local.wHour + 11) % 12 + 1,
        local.wMinute,
        if local.wHour < 12 { "AM" } else { "PM" }
    )
}

pub struct Tip {
    window: H,
    tool: TTTOOLINFOW,
    label: Vec<u16>,
}
impl Tip {
    pub unsafe fn set_font(&self, font: HFONT) {
        SendMessageW(self.window, WM_SETFONT, font as usize, 1);
    }

    pub unsafe fn new(owner: H, target: H) -> Self {
        InitCommonControlsEx(&INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_WIN95_CLASSES,
        });
        let window = CreateWindowExW(
            WS_EX_TOPMOST,
            wide("tooltips_class32").as_ptr(),
            std::ptr::null(),
            WS_POPUP | TTS_ALWAYSTIP | TTS_NOPREFIX,
            0,
            0,
            0,
            0,
            owner,
            0,
            GetModuleHandleW(std::ptr::null()),
            std::ptr::null(),
        );
        let classic = wide("");
        SetWindowTheme(window, classic.as_ptr(), classic.as_ptr());
        style_tip(window);
        let mut tool: TTTOOLINFOW = zeroed();
        // The inbox common-controls v5 rejects the v6 reserved pointer.
        tool.cbSize = std::mem::offset_of!(TTTOOLINFOW, lpReserved) as u32;
        tool.uFlags = TTF_IDISHWND | TTF_SUBCLASS;
        tool.hwnd = owner;
        tool.uId = target as usize;
        let mut label = wide("Weekly reset time unavailable");
        tool.lpszText = label.as_mut_ptr();
        SendMessageW(window, TTM_ADDTOOLW, 0, &tool as *const _ as isize);
        Self {
            window,
            tool,
            label,
        }
    }
    pub fn window(&self) -> H {
        self.window
    }

    #[cfg(test)]
    pub fn message(&self) -> String {
        String::from_utf16_lossy(&self.label[..self.label.len() - 1])
    }
    pub fn update(&mut self, s: &str) {
        let mut label = wide(s);
        if self.label == label {
            return;
        }
        self.tool.lpszText = label.as_mut_ptr();
        unsafe {
            SendMessageW(
                self.window,
                TTM_UPDATETIPTEXTW,
                0,
                &self.tool as *const _ as isize,
            );
        }
        self.label = label;
    }
}

pub unsafe fn style_tip(window: H) {
    SendMessageW(
        window,
        TTM_SETTIPBKCOLOR,
        theme::color(appearance::SURFACE) as usize,
        0,
    );
    SendMessageW(
        window,
        TTM_SETTIPTEXTCOLOR,
        theme::color(appearance::INK) as usize,
        0,
    );
}

pub unsafe fn position_tip_above_pointer(tooltip: H) -> bool {
    let mut pointer: POINT = zeroed();
    let mut bounds: RECT = zeroed();
    if GetCursorPos(&mut pointer) == 0 || GetWindowRect(tooltip, &mut bounds) == 0 {
        return false;
    }
    let mut monitor: MONITORINFO = zeroed();
    monitor.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(
        MonitorFromPoint(pointer, MONITOR_DEFAULTTONEAREST),
        &mut monitor,
    ) == 0
    {
        return false;
    }
    let width = bounds.right - bounds.left;
    let height = bounds.bottom - bounds.top;
    if width <= 0 || height <= 0 {
        return false;
    }
    let limits = monitor.rcWork;
    let x = (pointer.x - width / 2).clamp(limits.left, (limits.right - width).max(limits.left));
    let y = (pointer.y - height - 9).clamp(limits.top, (limits.bottom - height).max(limits.top));
    SetWindowPos(
        tooltip,
        0,
        x,
        y,
        0,
        0,
        SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
    ) != 0
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn meter_registers_tool_and_replaces_reset_message() {
        unsafe {
            let owner = CreateWindowExW(
                0,
                wide("STATIC").as_ptr(),
                std::ptr::null(),
                WS_OVERLAPPED,
                0,
                0,
                300,
                200,
                0,
                0,
                GetModuleHandleW(std::ptr::null()),
                std::ptr::null(),
            );
            let meter = control(
                owner,
                "STATIC",
                "34% weekly remaining",
                OWNER_LABEL | 0x100,
                USAGE,
                0,
            );
            let mut tip = Tip::new(owner, meter);
            assert_ne!(tip.window, 0);
            assert_eq!(SendMessageW(tip.window, TTM_GETTOOLCOUNT, 0, 0), 1);
            let expected = reset_text(Some(1795392000));
            tip.update(&expected);
            let mut buf = [0u16; 256];
            let mut tool = tip.tool;
            tool.lpszText = buf.as_mut_ptr();
            SendMessageW(
                tip.window,
                TTM_GETTEXTW,
                buf.len(),
                &mut tool as *mut _ as isize,
            );
            assert_eq!(
                String::from_utf16_lossy(&buf[..buf.iter().position(|c| *c == 0).unwrap()]),
                expected
            );
            DestroyWindow(owner);
        }
    }
    #[test]
    fn days_until_reset_rounds_up() {
        assert_eq!(days_left(3 * 86400 + 1, 0), " (4 Days)");
        assert_eq!(days_left(86400, 0), " (1 Day)");
        assert_eq!(days_left(1, 2), " (0 Days)");
    }
    #[test]
    fn workspace_and_reset() {
        assert_eq!(compact(r"C:\CodexLite\Games\Source"), r"C:\..\Games\Source");
        assert_eq!(compact(paths::DEFAULT_ROOT), paths::DEFAULT_ROOT);
        assert_eq!(compact(r"\\host\share\a\b\c"), r"\\host\share\..\b\c");
        assert!(reset_text(Some(1795392000)).contains("2026 at"));
        assert!(reset_text(None).contains("unavailable"));
    }
}
