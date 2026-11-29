use super::*;
use windows_sys::Win32::UI::{
    HiDpi::GetDpiForWindow,
    Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
};

pub const CENTER: u32 = 0x0001; // SS_CENTER
const CENTER_IMAGE: u32 = 0x0200; // SS_CENTERIMAGE
const END_ELLIPSIS: u32 = 0x4000; // SS_ENDELLIPSIS
const TITLE: i32 = 3498;
const CLOSE: i32 = 3499;

pub fn px(window: H, value: i32) -> i32 {
    let dpi = unsafe { GetDpiForWindow(window) }.max(96) as i32;
    value * dpi / 96
}

pub unsafe fn round_window(window: H) {
    if SetWindowSubclass(window, Some(round_proc), 154, 0) != 0 {
        apply_round_region(window);
    }
}

unsafe fn apply_round_region(window: H) {
    if IsZoomed(window) != 0 {
        SetWindowRgn(window, 0, 0);
        return;
    }
    let mut bounds: RECT = zeroed();
    if GetWindowRect(window, &mut bounds) == 0 {
        return;
    }
    let (width, height) = (bounds.right - bounds.left, bounds.bottom - bounds.top);
    if width <= 0 || height <= 0 {
        return;
    }
    let diameter = px(window, 24).min(width).min(height);
    let region = CreateRoundRectRgn(0, 0, width + 1, height + 1, diameter, diameter);
    if region != 0 && SetWindowRgn(window, region, 1) == 0 {
        DeleteObject(region);
    }
}

unsafe extern "system" fn round_proc(
    window: H,
    message: u32,
    w: usize,
    l: isize,
    subclass: usize,
    _: usize,
) -> isize {
    if message == WM_NCDESTROY {
        RemoveWindowSubclass(window, Some(round_proc), subclass);
    }
    if message == WM_WINDOWPOSCHANGED && l != 0
        && (*(l as *const WINDOWPOS)).flags & SWP_NOSIZE == 0
    {
        apply_round_region(window);
    }
    DefSubclassProc(window, message, w, l)
}

pub unsafe fn content_font(window: H) -> HFONT {
    theme::general(|settings| {
        app_font(
            settings.content_face.name(),
            px(window, settings.content_font as i32),
            400,
        )
    })
}

pub unsafe fn input_color(dc: HDC) -> HBRUSH {
    let fill = appearance::highlight_color(appearance::COMPOSER, 6);
    SetTextColor(dc, theme::color(appearance::INK));
    SetBkColor(dc, fill);
    SetDCBrushColor(dc, fill);
    GetStockObject(DC_BRUSH)
}

pub fn header(window: H) -> i32 {
    px(window, 46)
}

pub unsafe fn work_area(window: H) -> RECT {
    let mut monitor: MONITORINFO = zeroed();
    monitor.cbSize = size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(
        MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST),
        &mut monitor,
    ) != 0
    {
        monitor.rcWork
    } else {
        RECT {
            right: GetSystemMetrics(SM_CXSCREEN),
            bottom: GetSystemMetrics(SM_CYSCREEN),
            ..zeroed()
        }
    }
}

pub unsafe fn place(window: H, area: RECT, anchor: RECT, width: i32, height: i32) {
    let left = (anchor.left + (anchor.right - anchor.left - width) / 2)
        .clamp(area.left, (area.right - width).max(area.left));
    let top = (anchor.top + (anchor.bottom - anchor.top - height) / 2)
        .clamp(area.top, (area.bottom - height).max(area.top));
    SetWindowPos(window, 0, left, top, width, height, SWP_NOZORDER);
}

unsafe fn caption_layout(window: H) {
    let mut bounds: RECT = zeroed();
    GetClientRect(window, &mut bounds);
    let height = header(window);
    let inset = px(window, 56);
    let button = px(window, 32);
    MoveWindow(
        GetDlgItem(window, TITLE),
        inset,
        0,
        (bounds.right - 2 * inset).max(1),
        height,
        1,
    );
    MoveWindow(
        GetDlgItem(window, CLOSE),
        bounds.right - px(window, 10) - button,
        (height - button) / 2,
        button,
        button,
        1,
    );
}

pub unsafe fn install(window: H, title: &str) -> HFONT {
    set(window, title);
    appearance::popup_chrome(window);
    let font = content_font(window);
    control(
        window,
        "STATIC",
        title,
        CENTER | CENTER_IMAGE | END_ELLIPSIS | options::SS_NOPREFIX,
        TITLE as usize,
        font,
    );
    let close = control(
        window,
        "BUTTON",
        "×",
        BS_OWNERDRAW as u32,
        CLOSE as usize,
        font,
    );
    appearance::install_hover(close);
    if SetWindowSubclass(window, Some(caption_proc), 153, font as usize) == 0 {
        SendDlgItemMessageW(window, TITLE, WM_SETFONT, 0, 1);
        SendMessageW(close, WM_SETFONT, 0, 1);
        DeleteObject(font);
        return GetStockObject(DEFAULT_GUI_FONT);
    }
    caption_layout(window);
    font
}

unsafe extern "system" fn caption_proc(
    window: H,
    message: u32,
    w: usize,
    l: isize,
    subclass: usize,
    font: usize,
) -> isize {
    match message {
        WM_SIZE => caption_layout(window),
        WM_SETTEXT => {
            SendDlgItemMessageW(window, TITLE, WM_SETTEXT, w, l);
        }
        WM_NCHITTEST => {
            let hit = DefSubclassProc(window, message, w, l);
            if hit == HTCLIENT as isize {
                let mut point = POINT {
                    x: l as i16 as i32,
                    y: (l >> 16) as i16 as i32,
                };
                ScreenToClient(window, &mut point);
                if point.y >= 0 && point.y < header(window) {
                    return HTCAPTION as isize;
                }
            }
            return hit;
        }
        WM_ERASEBKGND => {
            let dc = w as HDC;
            let mut client: RECT = zeroed();
            GetClientRect(window, &mut client);
            let brush = appearance::options_color(dc);
            FillRect(dc, &client, brush);
            return 1;
        }
        WM_COMMAND if w & 65535 == CLOSE as usize => {
            SendMessageW(window, WM_CLOSE, 0, 0);
            return 1;
        }
        WM_DRAWITEM if w == CLOSE as usize && l != 0 => {
            appearance::settings_button(
                &*(l as *const DRAWITEMSTRUCT),
                None,
                appearance::SettingsButton::Action,
            );
            return 1;
        }
        WM_NCDESTROY => {
            RemoveWindowSubclass(window, Some(caption_proc), subclass);
            let result = DefSubclassProc(window, message, w, l);
            DeleteObject(font as HFONT);
            return result;
        }
        _ => {}
    }
    DefSubclassProc(window, message, w, l)
}
