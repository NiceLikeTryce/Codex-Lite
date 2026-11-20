//! Draw Codex Lite’s title bar without using the system’s non-client theme.
use super::*;
use std::cell::Cell;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    TrackMouseEvent, TME_LEAVE, TME_NONCLIENT, TRACKMOUSEEVENT,
};

const CAPTION: i32 = 34;
const BUTTON: i32 = 46;
const EDGE: i32 = 5;
const THEMED_CAPTION: u32 = 0x00ae;
const THEMED_FRAME: u32 = 0x00af;

thread_local! {
    static HOVER: Cell<(H, u32)> = const { Cell::new((0, 0)) };
}

fn caption_button(hit: u32) -> bool {
    matches!(hit, HTMINBUTTON | HTMAXBUTTON | HTCLOSE)
}

fn button_color(hit: u32, base: u32, ink: u32) -> (u32, u32) {
    if hit == HTCLOSE {
        // COLORREF uses BGR byte order.
        return (0x2511c4, 0xffffff);
    }
    let color = [0, 8, 16].into_iter().fold(0, |color, shift| {
        let background = (base >> shift) & 255;
        let foreground = (ink >> shift) & 255;
        color | (((background * 84 + foreground * 16 + 50) / 100) << shift)
    });
    (color, ink)
}

unsafe fn update_hover(window: H, hit: u32) {
    let previous = HOVER.get();
    let next = if caption_button(hit) {
        (window, hit)
    } else {
        (0, 0)
    };
    if previous == next || (next.0 == 0 && previous.0 != window) {
        return;
    }
    HOVER.set(next);
    if next.0 != 0 && previous.0 != window {
        let mut tracking = TRACKMOUSEEVENT {
            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_NONCLIENT | TME_LEAVE,
            hwndTrack: window,
            dwHoverTime: 0,
        };
        TrackMouseEvent(&mut tracking);
    }
    paint(window);
}

pub fn light() -> bool {
    theme::is_light()
}
pub unsafe fn refresh(w: H) {
    // DWMWA_NCRENDERING_POLICY. Disable themed non-client composition for this window.
    let policy: i32 = 1;
    windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute(w, 2, &policy as *const _ as _, 4);
    SetWindowPos(
        w,
        0,
        0,
        0,
        0,
        0,
        SWP_FRAMECHANGED | SWP_NOSIZE | SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
    );
    RedrawWindow(w, std::ptr::null(), 0, RDW_INVALIDATE | RDW_FRAME);
}
unsafe fn caption(w: H) -> RECT {
    let mut window: RECT = zeroed();
    GetWindowRect(w, &mut window);
    if IsZoomed(w) != 0 {
        let mut monitor: MONITORINFO = zeroed();
        monitor.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST), &mut monitor) != 0 {
            let work = monitor.rcWork;
            window.left = window.left.max(work.left);
            window.top = window.top.max(work.top);
            window.right = window.right.min(work.right);
            window.bottom = window.bottom.min(work.bottom);
        }
    }
    window.bottom = window.top + CAPTION;
    window
}
unsafe fn paint(w: H) {
    let mut whole: RECT = zeroed();
    GetWindowRect(w, &mut whole);
    let mut bar = caption(w);
    OffsetRect(&mut bar, -whole.left, -whole.top);
    let dc = GetWindowDC(w);
    if dc == 0 {
        return;
    }
    let (background, foreground, border) = appearance::caption_colors();
    SetDCBrushColor(dc, background);
    let brush = GetStockObject(DC_BRUSH);
    FillRect(dc, &bar, brush);
    SetDCBrushColor(dc, border);
    let outline = RECT {
        left: 0,
        top: 0,
        right: whole.right - whole.left,
        bottom: whole.bottom - whole.top,
    };
    FrameRect(dc, &outline, brush);
    SetBkMode(dc, TRANSPARENT as i32);
    SetTextColor(dc, foreground);
    let (face, size) = theme::client(|settings| (settings.ui_face.name(), settings.ui_font_size));
    let ui_font = app_font(face, size as i32 - 1, 400);
    let font = SelectObject(dc, ui_font);
    let icon = app_icon_at(20);
    if icon != 0 {
        DrawIconEx(
            dc,
            bar.left + 13,
            bar.top + 7,
            icon,
            20,
            20,
            0,
            0,
            DI_NORMAL,
        );
    }
    let mut title = RECT {
        left: bar.left + 42,
        right: bar.right - BUTTON * 3,
        ..bar
    };
    DrawTextW(
        dc,
        wide("Codex Lite").as_ptr(),
        -1,
        &mut title,
        DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
    );
    for (i, label) in ["×", if IsZoomed(w) != 0 { "❐" } else { "□" }, "−"]
        .into_iter()
        .enumerate()
    {
        let hit = [HTCLOSE, HTMAXBUTTON, HTMINBUTTON][i];
        let right = bar.right - i as i32 * BUTTON;
        let mut button = RECT {
            left: right - BUTTON,
            right,
            ..bar
        };
        if HOVER.get() == (w, hit) {
            let (fill, label) = button_color(hit, background, foreground);
            SetDCBrushColor(dc, fill);
            FillRect(dc, &button, brush);
            SetTextColor(dc, label);
        } else {
            SetTextColor(dc, foreground);
        }
        DrawTextW(
            dc,
            wide(label).as_ptr(),
            -1,
            &mut button,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
    }
    SelectObject(dc, font);
    DeleteObject(ui_font);
    ReleaseDC(w, dc);
}
pub unsafe fn message(w: H, msg: u32, wp: usize, lp: isize) -> Option<isize> {
    match msg {
        WM_NCMOUSEMOVE => update_hover(w, wp as u32),
        WM_MOUSEMOVE | WM_NCMOUSELEAVE => update_hover(w, 0),
        WM_NCDESTROY if HOVER.get().0 == w => HOVER.set((0, 0)),
        WM_NCACTIVATE if wp == 0 && HOVER.get().0 == w => HOVER.set((0, 0)),
        _ => {}
    }
    if !matches!(
        msg,
        WM_NCCALCSIZE
            | WM_NCPAINT
            | WM_NCACTIVATE
            | WM_NCHITTEST
            | WM_NCLBUTTONDOWN
            | WM_NCLBUTTONUP
            | THEMED_CAPTION
            | THEMED_FRAME
    ) {
        return None;
    }
    match msg {
        THEMED_CAPTION | THEMED_FRAME => Some(0),
        WM_NCCALCSIZE if lp != 0 => {
            let rect = &mut *(lp as *mut RECT);
            if IsZoomed(w) != 0 {
                let mut monitor: MONITORINFO = zeroed();
                monitor.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
                if GetMonitorInfoW(
                    MonitorFromRect(rect, MONITOR_DEFAULTTONEAREST),
                    &mut monitor,
                ) != 0
                {
                    *rect = monitor.rcWork;
                }
            } else {
                rect.left += EDGE;
                rect.right -= EDGE;
                rect.bottom -= EDGE;
            }
            rect.top += CAPTION;
            Some(0)
        }
        WM_NCPAINT | WM_NCACTIVATE => {
            paint(w);
            Some((msg == WM_NCACTIVATE) as isize)
        }
        WM_NCHITTEST => {
            let x = lp as i16 as i32;
            let y = (lp >> 16) as i16 as i32;
            let bar = caption(w);
            let mut full: RECT = zeroed();
            GetWindowRect(w, &mut full);
            if IsZoomed(w) == 0 {
                let left = x < full.left + EDGE;
                let right = x >= full.right - EDGE;
                let top = y < full.top + EDGE;
                let bottom = y >= full.bottom - EDGE;
                let hit = match (left, right, top, bottom) {
                    (true, _, true, _) => HTTOPLEFT,
                    (_, true, true, _) => HTTOPRIGHT,
                    (true, _, _, true) => HTBOTTOMLEFT,
                    (_, true, _, true) => HTBOTTOMRIGHT,
                    (true, _, _, _) => HTLEFT,
                    (_, true, _, _) => HTRIGHT,
                    (_, _, true, _) => HTTOP,
                    (_, _, _, true) => HTBOTTOM,
                    _ => HTCLIENT,
                };
                if hit != HTCLIENT {
                    return Some(hit as isize);
                }
            }
            Some(
                if x >= bar.left && x < bar.right && y >= bar.top && y < bar.bottom {
                    match (bar.right - x - 1) / BUTTON {
                        0 => HTCLOSE,
                        1 => HTMAXBUTTON,
                        2 => HTMINBUTTON,
                        _ => HTCAPTION,
                    }
                } else {
                    HTCLIENT
                } as isize,
            )
        }
        WM_NCLBUTTONDOWN if matches!(wp as u32, HTMINBUTTON | HTMAXBUTTON | HTCLOSE) => Some(0),
        WM_NCLBUTTONUP => {
            match wp as u32 {
                HTMINBUTTON => {
                    ShowWindow(w, SW_MINIMIZE);
                }
                HTMAXBUTTON => {
                    ShowWindow(
                        w,
                        if IsZoomed(w) != 0 {
                            SW_RESTORE
                        } else {
                            SW_MAXIMIZE
                        },
                    );
                }
                HTCLOSE => {
                    PostMessageW(w, WM_CLOSE, 0, 0);
                }
                _ => return None,
            }
            Some(0)
        }
        _ => None,
    }
}

#[cfg(test)]
#[test]
fn caption_hover_keeps_minimize_and_maximize_neutral_and_close_red() {
    let (neutral, ink) = button_color(HTMINBUTTON, 0x202020, 0xffffff);
    assert!(neutral > 0x202020 && neutral < 0xffffff);
    assert_eq!(
        (neutral, ink),
        button_color(HTMAXBUTTON, 0x202020, 0xffffff)
    );
    let (close, ink) = button_color(HTCLOSE, 0x202020, 0xffffff);
    assert!((close & 255) > (close >> 16) * 3);
    assert_eq!(ink, 0xffffff);
}
