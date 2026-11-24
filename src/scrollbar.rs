use super::*;
use std::sync::OnceLock;
use std::time::Instant;
use windows_sys::Win32::UI::{
    Input::KeyboardAndMouse::{
        GetCapture, ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TME_NONCLIENT,
        TRACKMOUSEEVENT,
    },
    Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
};

const HOLD_MS: u64 = 650;
const FADE_MS: u64 = 220;
const TIMER: usize = 0x5342;
const SIDEBAR_SCROLL_WIDTH: i32 = 14;

#[derive(Clone, Copy)]
struct Bar {
    overlay: H,
    high_contrast: bool,
    hover: bool,
    dragging: bool,
    updating: bool,
    wheel: i32,
    drag_offset: i32,
    active: Option<Instant>,
    opacity: u8,
    top: i32,
    bottom: i32,
    visible: bool,
    bounds: [i32; 4],
}
thread_local! {static BARS:RefCell<HashMap<H,Bar>>=RefCell::new(HashMap::new());}
fn snapshot(h: H) -> Option<Bar> {
    BARS.with(|v| v.borrow().get(&h).copied())
}
fn opacity(elapsed: u64) -> u8 {
    if elapsed <= HOLD_MS {
        255
    } else {
        let progress = ((elapsed - HOLD_MS) as f64 / FADE_MS as f64).min(1.0);
        let eased = progress * progress * (3.0 - 2.0 * progress);
        (255.0 * (1.0 - eased)).round() as u8
    }
}
pub unsafe fn install(h: H) {
    static CLASS: OnceLock<u16> = OnceLock::new();
    let atom = *CLASS.get_or_init(|| {
        let mut c: WNDCLASSW = zeroed();
        c.hInstance = GetModuleHandleW(std::ptr::null());
        c.lpfnWndProc = Some(overlay_proc);
        // Keep the registration string alive through RegisterClassW.
        let name = wide("CodexLiteScrollOverlay");
        c.lpszClassName = name.as_ptr();
        RegisterClassW(&c)
    });
    if atom == 0 {
        return;
    }
    let overlay = CreateWindowExW(
        WS_EX_NOACTIVATE,
        atom as usize as *const u16,
        std::ptr::null(),
        WS_CHILD | WS_CLIPSIBLINGS,
        0,
        0,
        1,
        1,
        GetParent(h),
        0,
        GetModuleHandleW(std::ptr::null()),
        std::ptr::null(),
    );
    if overlay == 0 {
        return;
    }
    SetWindowLongPtrW(overlay, GWLP_USERDATA, h);
    BARS.with(|v| {
        v.borrow_mut().insert(
            h,
            Bar {
                overlay,
                high_contrast: high_contrast(),
                hover: false,
                dragging: false,
                updating: false,
                wheel: 0,
                drag_offset: 0,
                active: None,
                opacity: 0,
                top: 0,
                bottom: 0,
                visible: false,
                bounds: [0; 4],
            },
        )
    });
    if SetWindowSubclass(h, Some(owner_proc), 2, 0) == 0 {
        BARS.with(|v| v.borrow_mut().remove(&h));
        DestroyWindow(overlay);
    } else if is_sidebar(h) {
        let style = GetWindowLongPtrW(h, GWL_STYLE) & !(WS_VSCROLL as isize);
        SetWindowLongPtrW(h, GWL_STYLE, style);
        SetWindowPos(
            h,
            0,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
}

unsafe fn is_sidebar(list: H) -> bool {
    GetDlgCtrlID(list) as usize == LIST
}

struct SidebarTrack {
    bounds: RECT,
    page: i32,
    max_top: i32,
    thumb_top: i32,
    thumb_height: i32,
}

pub(super) unsafe fn sidebar_scrollbar_at(list: H, point: isize) -> bool {
    snapshot(list).is_some_and(|bar| bar.hover || bar.opacity > 0)
        && sidebar_track(list).is_some_and(|track| {
            let x = point as i16 as i32;
            let y = (point >> 16) as i16 as i32;
            (track.bounds.left..track.bounds.right).contains(&x)
                && (0..track.bounds.bottom).contains(&y)
        })
}

unsafe fn sidebar_track(list: H) -> Option<SidebarTrack> {
    let mut bounds: RECT = zeroed();
    if GetClientRect(list, &mut bounds) == 0
        || bounds.bottom <= 0
        || bounds.right <= SIDEBAR_SCROLL_WIDTH
    {
        return None;
    }
    let count = SendMessageW(list, LB_GETCOUNT, 0, 0).max(0) as i32;
    let row_height = SendMessageW(list, LB_GETITEMHEIGHT, 0, 0).max(1) as i32;
    let page = (bounds.bottom / row_height).max(1);
    let max_top = count - page;
    if max_top <= 0 {
        return None;
    }
    let top = SendMessageW(list, LB_GETTOPINDEX, 0, 0).clamp(0, max_top as isize) as i32;
    let thumb_height = (bounds.bottom * page / count).max(18).min(bounds.bottom);
    let thumb_top = (bounds.bottom - thumb_height) * top / max_top;
    bounds.left = bounds.right - SIDEBAR_SCROLL_WIDTH;
    Some(SidebarTrack {
        bounds,
        page,
        max_top,
        thumb_top,
        thumb_height,
    })
}
unsafe extern "system" fn overlay_proc(h: H, m: u32, w: usize, l: isize) -> isize {
    match m {
        WM_NCHITTEST => HTTRANSPARENT as isize,
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = zeroed();
            let dc = BeginPaint(h, &mut ps);
            let owner = GetWindowLongPtrW(h, GWLP_USERDATA);
            let mut r: RECT = zeroed();
            GetClientRect(h, &mut r);
            appearance::scroll_track(dc, r, owner, h);
            if let Some(bar) = snapshot(owner) {
                if bar.opacity > 0 {
                    let hot = bar.hover || bar.dragging;
                    let dpi = windows_sys::Win32::UI::HiDpi::GetDpiForWindow(h).max(96) as i32;
                    if let Some(thumb) =
                        thumb_rect(r, bar.top, bar.bottom, (if hot { 8 } else { 5 }) * dpi / 96)
                    {
                        appearance::scroll_thumb(dc, thumb, owner, hot, bar.opacity);
                    }
                }
            }
            EndPaint(h, &ps);
            0
        }
        WM_TIMER if w == TIMER => {
            let owner = GetWindowLongPtrW(h, GWLP_USERDATA);
            animate(owner);
            0
        }
        _ => DefWindowProcW(h, m, w, l),
    }
}
unsafe fn animate(owner: H) {
    let Some(bar) = snapshot(owner) else { return };
    KillTimer(bar.overlay, TIMER);
    let elapsed = bar
        .active
        .map(|t| t.elapsed().as_millis() as u64)
        .unwrap_or(u64::MAX);
    let alpha = if bar.hover || bar.dragging {
        255
    } else {
        if theme::client(|settings| settings.reduce_motion) {
            if elapsed <= HOLD_MS {
                255
            } else {
                0
            }
        } else {
            opacity(elapsed)
        }
    };
    if alpha != bar.opacity {
        BARS.with(|v| {
            if let Some(b) = v.borrow_mut().get_mut(&owner) {
                b.opacity = alpha;
            }
        });
        if is_sidebar(owner) {
            if alpha == 0 {
                ShowWindow(bar.overlay, SW_HIDE);
                InvalidateRect(owner, std::ptr::null(), 0);
            } else if !bar.updating && IsWindowVisible(bar.overlay) == 0 {
                SetWindowPos(
                    bar.overlay,
                    HWND_TOP,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
                appearance::raise_sidebar_toggle(GetParent(owner));
            }
        }
        InvalidateRect(bar.overlay, std::ptr::null(), 0);
    }
    if bar.visible && !bar.hover && !bar.dragging && alpha > 0 {
        let delay = if elapsed < HOLD_MS {
            HOLD_MS - elapsed + 1
        } else {
            16
        };
        SetTimer(bar.overlay, TIMER, delay as u32, None);
    }
}
unsafe fn sync(h: H, scroll: bool, hover_event: Option<bool>) {
    let Some(old) = snapshot(h) else { return };
    if old.updating {
        return;
    }
    let sidebar = is_sidebar(h);
    let parent = GetParent(h);
    let quiet = if appearance::sidebar_motion_width(parent).is_some() {
        SWP_NOREDRAW
    } else {
        0
    };
    let geometry = if IsWindowVisible(h) == 0 {
        None
    } else if sidebar {
        sidebar_track(h).map(|track| {
            let mut bounds = track.bounds;
            MapWindowPoints(h, parent, (&mut bounds as *mut RECT).cast(), 2);
            (
                bounds,
                track.thumb_top,
                track.thumb_top + track.thumb_height,
            )
        })
    } else {
        let mut i: SCROLLBARINFO = zeroed();
        i.cbSize = std::mem::size_of_val(&i) as u32;
        if !old.high_contrast
            && GetWindowLongPtrW(h, GWL_STYLE) & WS_VSCROLL as isize != 0
            && GetScrollBarInfo(h, OBJID_VSCROLL, &mut i) != 0
            && i.rgstate[0] & 0x8000 == 0
            && i.rcScrollBar.right > i.rcScrollBar.left
        {
            MapWindowPoints(0, parent, (&mut i.rcScrollBar as *mut RECT).cast(), 2);
            Some((i.rcScrollBar, i.xyThumbTop, i.xyThumbBottom))
        } else {
            None
        }
    };
    let Some((r, top, bottom)) = geometry else {
        if old.visible {
            BARS.with(|v| {
                if let Some(b) = v.borrow_mut().get_mut(&h) {
                    b.visible = false;
                    b.hover = false;
                    b.dragging = false;
                    b.opacity = 0;
                    b.active = None;
                }
            });
            KillTimer(old.overlay, TIMER);
            if quiet != 0 {
                SetWindowPos(
                    old.overlay,
                    0,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE
                        | SWP_NOSIZE
                        | SWP_NOZORDER
                        | SWP_NOACTIVATE
                        | SWP_HIDEWINDOW
                        | quiet,
                );
            } else {
                ShowWindow(old.overlay, SW_HIDE);
            }
        }
        return;
    };
    let hover = hover_event.unwrap_or(old.hover);
    let bounds = [r.left, r.top, r.right - r.left, r.bottom - r.top];
    let changed = old.top != top || old.bottom != bottom;
    // Rebuilding a sidebar group changes the thumb's size without scrolling.
    let activity = scroll
        || hover != old.hover
        || (!sidebar && changed && old.visible && old.bounds == bounds);
    BARS.with(|v| {
        if let Some(b) = v.borrow_mut().get_mut(&h) {
            b.visible = true;
            b.hover = hover;
            b.bounds = bounds;
            b.top = top;
            b.bottom = bottom;
            if activity {
                b.active = Some(Instant::now());
            }
        }
    });
    if !old.visible || bounds != old.bounds {
        SetWindowPos(
            old.overlay,
            HWND_TOP,
            bounds[0],
            bounds[1],
            bounds[2],
            bounds[3],
            SWP_NOACTIVATE
                | quiet
                | if !sidebar || old.opacity > 0 {
                    SWP_SHOWWINDOW
                } else {
                    0
                },
        );
        if sidebar {
            appearance::raise_sidebar_toggle(parent);
        }
    }
    if activity {
        animate(h);
    }
    if changed || hover != old.hover || !old.visible {
        InvalidateRect(old.overlay, std::ptr::null(), 0);
    }
    if sidebar && (changed || scroll) {
        appearance::invalidate_sidebar_toggle(GetParent(h));
    }
}
pub unsafe fn begin_sidebar_update(list: H, structural: bool) {
    let overlay = BARS.with(|bars| {
        let mut bars = bars.borrow_mut();
        let bar = bars.get_mut(&list)?;
        bar.updating = true;
        if structural {
            bar.active = None;
            bar.opacity = 0;
            bar.hover = false;
            Some(bar.overlay)
        } else {
            None
        }
    });
    if let Some(overlay) = overlay {
        KillTimer(overlay, TIMER);
        if IsWindowVisible(overlay) != 0 {
            ShowWindow(overlay, SW_HIDE);
        }
    }
}

pub unsafe fn end_sidebar_update(list: H) {
    BARS.with(|bars| {
        if let Some(bar) = bars.borrow_mut().get_mut(&list) {
            bar.updating = false;
        }
    });
    sync(list, false, None);
}

unsafe fn sidebar_scroll_message(list: H, message: u32, w: usize, l: isize) -> Option<isize> {
    if !matches!(
        message,
        WM_MOUSEWHEEL
            | WM_VSCROLL
            | WM_MOUSEMOVE
            | WM_LBUTTONDOWN
            | WM_LBUTTONUP
            | WM_CAPTURECHANGED
            | WM_CANCELMODE
    ) {
        return None;
    }
    let bar = snapshot(list)?;
    if bar.updating {
        return None;
    }
    if matches!(message, WM_CAPTURECHANGED | WM_CANCELMODE) && bar.dragging {
        BARS.with(|bars| {
            if let Some(bar) = bars.borrow_mut().get_mut(&list) {
                bar.dragging = false;
            }
        });
        if message == WM_CANCELMODE && GetCapture() == list {
            ReleaseCapture();
        }
        sync(list, false, Some(false));
        return None;
    }
    let track = sidebar_track(list)?;
    let top = SendMessageW(list, LB_GETTOPINDEX, 0, 0).max(0) as i32;
    let move_to = |target: i32| unsafe {
        SendMessageW(
            list,
            LB_SETTOPINDEX,
            target.clamp(0, track.max_top) as usize,
            0,
        );
        sync(list, true, None);
    };
    let x = l as i16 as i32;
    let y = (l >> 16) as i16 as i32;
    match message {
        WM_MOUSEWHEEL => {
            let delta = (w >> 16) as i16 as i32;
            let notches = BARS.with(|bars| {
                let mut bars = bars.borrow_mut();
                let bar = bars.get_mut(&list).unwrap();
                bar.wheel += delta;
                let notches = bar.wheel / 120;
                bar.wheel %= 120;
                notches
            });
            let mut lines: u32 = 3;
            SystemParametersInfoW(
                SPI_GETWHEELSCROLLLINES,
                0,
                (&mut lines as *mut u32).cast(),
                0,
            );
            let distance = if lines == u32::MAX {
                track.page
            } else {
                lines.min(i32::MAX as u32) as i32
            };
            if notches != 0 && distance != 0 {
                move_to(top.saturating_sub(notches.saturating_mul(distance)));
            }
            Some(0)
        }
        WM_VSCROLL => {
            let target = match w as u16 as i32 {
                SB_LINEUP => top - 1,
                SB_LINEDOWN => top + 1,
                SB_PAGEUP => top - track.page,
                SB_PAGEDOWN => top + track.page,
                SB_TOP => 0,
                SB_BOTTOM => track.max_top,
                _ => return None,
            };
            move_to(target);
            Some(0)
        }
        WM_LBUTTONDOWN
            if (track.bounds.left..track.bounds.right).contains(&x)
                && (0..track.bounds.bottom).contains(&y)
                && (bar.hover || bar.opacity > 0) =>
        {
            if (track.thumb_top..track.thumb_top + track.thumb_height).contains(&y) {
                SetCapture(list);
                BARS.with(|bars| {
                    let mut bars = bars.borrow_mut();
                    let bar = bars.get_mut(&list).unwrap();
                    bar.dragging = GetCapture() == list;
                    bar.drag_offset = y - track.thumb_top;
                });
                sync(list, true, Some(true));
            } else {
                move_to(if y < track.thumb_top {
                    top - track.page
                } else {
                    top + track.page
                });
            }
            Some(0)
        }
        WM_MOUSEMOVE if bar.dragging => {
            let travel = (track.bounds.bottom - track.thumb_height).max(1);
            let offset = (y - bar.drag_offset).clamp(0, travel);
            move_to((offset * track.max_top + travel / 2) / travel);
            Some(0)
        }
        WM_LBUTTONUP if bar.dragging => {
            if GetCapture() == list {
                ReleaseCapture();
            }
            Some(0)
        }
        _ => None,
    }
}

unsafe extern "system" fn owner_proc(
    h: H,
    m: u32,
    w: usize,
    l: isize,
    id: usize,
    _: usize,
) -> isize {
    let sidebar = is_sidebar(h);
    if sidebar {
        if let Some(handled) = sidebar_scroll_message(h, m, w, l) {
            return handled;
        }
    }
    if m == WM_NCDESTROY {
        let old = BARS.with(|v| v.borrow_mut().remove(&h));
        RemoveWindowSubclass(h, Some(owner_proc), id);
        if let Some(old) = old {
            if IsWindow(old.overlay) != 0 {
                DestroyWindow(old.overlay);
            }
        }
        return DefSubclassProc(h, m, w, l);
    }
    if m == WM_SETTINGCHANGE {
        let native = high_contrast();
        BARS.with(|v| {
            if let Some(b) = v.borrow_mut().get_mut(&h) {
                b.high_contrast = native;
            }
        });
    }
    if !sidebar && m == WM_NCMOUSEMOVE && w == HTVSCROLL as usize {
        let mut t = TRACKMOUSEEVENT {
            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE | TME_NONCLIENT,
            hwndTrack: h,
            dwHoverTime: 0,
        };
        TrackMouseEvent(&mut t);
    }
    let drag = !sidebar && m == WM_NCLBUTTONDOWN && w == HTVSCROLL as usize;
    if drag {
        BARS.with(|v| {
            if let Some(b) = v.borrow_mut().get_mut(&h) {
                b.dragging = true;
            }
        });
        sync(h, true, Some(true));
    }
    let previous_top = if sidebar && m == WM_KEYDOWN {
        SendMessageW(h, LB_GETTOPINDEX, 0, 0)
    } else {
        -1
    };
    let r = DefSubclassProc(h, m, w, l);
    if drag {
        BARS.with(|v| {
            if let Some(b) = v.borrow_mut().get_mut(&h) {
                b.dragging = false;
            }
        });
    }
    let scrolling = matches!(m, WM_VSCROLL | WM_MOUSEWHEEL | EM_LINESCROLL)
        || (previous_top >= 0 && SendMessageW(h, LB_GETTOPINDEX, 0, 0) != previous_top);
    if drag
        || scrolling
        || matches!(
            m,
            WM_PAINT
                | WM_NCPAINT
                | WM_NCMOUSEMOVE
                | WM_NCMOUSELEAVE
                | WM_MOUSEMOVE
                | WM_MOUSELEAVE
                | WM_KEYDOWN
                | WM_WINDOWPOSCHANGED
                | WM_SHOWWINDOW
                | WM_SETREDRAW
                | WM_SETTINGCHANGE
                | LB_SETTOPINDEX
                | document::SET_SCROLL_POS
        )
    {
        let hover_event = match m {
            WM_MOUSEMOVE if sidebar => {
                let x = l as i16 as i32;
                let y = (l >> 16) as i16 as i32;
                let hover = sidebar_track(h).is_some_and(|track| {
                    (track.bounds.left..track.bounds.right).contains(&x)
                        && (0..track.bounds.bottom).contains(&y)
                });
                if hover && snapshot(h).is_some_and(|bar| !bar.hover) {
                    TrackMouseEvent(&mut TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: h,
                        dwHoverTime: 0,
                    });
                }
                Some(hover)
            }
            WM_NCMOUSEMOVE if !sidebar => Some(w == HTVSCROLL as usize),
            WM_NCMOUSELEAVE | WM_MOUSEMOVE | WM_MOUSELEAVE => Some(false),
            _ => None,
        };
        sync(h, scrolling || drag, hover_event);
    }
    r
}
unsafe fn high_contrast() -> bool {
    use windows_sys::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
    let mut hc: HIGHCONTRASTW = zeroed();
    hc.cbSize = std::mem::size_of_val(&hc) as u32;
    SystemParametersInfoW(
        SPI_GETHIGHCONTRAST,
        hc.cbSize,
        (&mut hc as *mut HIGHCONTRASTW).cast(),
        0,
    ) != 0
        && hc.dwFlags & HCF_HIGHCONTRASTON != 0
}
fn thumb_rect(track: RECT, top: i32, bottom: i32, width: i32) -> Option<RECT> {
    let available = track.right - track.left;
    if available < 2 || bottom <= top {
        return None;
    }
    let width = width.min(available);
    let left = track.left + (available - width) / 2;
    let r = RECT {
        left,
        right: left + width,
        top: (track.top + top).max(track.top),
        bottom: (track.top + bottom).min(track.bottom),
    };
    (r.bottom > r.top).then_some(r)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn thumb_stays_centered_inside_native_hit_area() {
        let track = RECT {
            left: 94,
            right: 111,
            top: 10,
            bottom: 300,
        };
        let idle = thumb_rect(track, 17, 45, 5).unwrap();
        let hovered = thumb_rect(track, 17, 45, 8).unwrap();
        assert_eq!(
            (idle.left, idle.right, idle.top, idle.bottom),
            (100, 105, 27, 55)
        );
        assert!(hovered.left < idle.left && hovered.right > idle.right);
        assert!(thumb_rect(track, 17, 17, 5).is_none());
    }
}

#[cfg(test)]
mod fade_tests {
    use super::*;
    use std::time::Duration;
    #[test]
    fn sidebar_tracks_mouse_and_scroll_then_stops_its_timer() {
        unsafe {
            let host = CreateWindowExW(
                0,
                wide("STATIC").as_ptr(),
                wide("Sidebar repaint test").as_ptr(),
                WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
                0,
                0,
                400,
                300,
                0,
                0,
                GetModuleHandleW(std::ptr::null()),
                std::ptr::null(),
            );
            assert_ne!(host, 0);
            let list = control(
                host,
                "LISTBOX",
                "",
                WS_VSCROLL | LBS_NOINTEGRALHEIGHT as u32,
                LIST,
                GetStockObject(DEFAULT_GUI_FONT),
            );
            MoveWindow(list, 10, 10, 180, 130, 0);
            for i in 0..45 {
                SendMessageW(
                    list,
                    LB_ADDSTRING,
                    0,
                    wide(&format!("Chat {i}")).as_ptr() as isize,
                );
            }
            install(list);
            assert_eq!(GetWindowLongPtrW(list, GWL_STYLE) & WS_VSCROLL as isize, 0);
            ShowWindow(host, SW_SHOWNOACTIVATE);
            UpdateWindow(host);
            sync(list, false, None);
            let bar = snapshot(list).unwrap();
            assert!(bar.visible);
            for i in 45..90 {
                SendMessageW(
                    list,
                    LB_ADDSTRING,
                    0,
                    wide(&format!("Chat {i}")).as_ptr() as isize,
                );
            }
            sync(list, false, None);
            let rebuilt = snapshot(list).unwrap();
            assert_ne!(rebuilt.bottom, bar.bottom);
            assert_eq!(rebuilt.opacity, 0);
            assert_eq!(IsWindowVisible(bar.overlay), 0);
            assert_eq!(
                SendMessageW(bar.overlay, WM_NCHITTEST, 0, 0),
                HTTRANSPARENT as isize
            );
            let track = sidebar_track(list).unwrap();
            SendMessageW(
                list,
                WM_MOUSEMOVE,
                0,
                (10 << 16) | track.bounds.left as isize,
            );
            assert_eq!(snapshot(list).unwrap().opacity, 255);
            SendMessageW(list, WM_MOUSELEAVE, 0, 0);
            let original = SendMessageW(list, LB_GETTOPINDEX, 0, 0);
            SendMessageW(list, WM_VSCROLL, SB_PAGEDOWN as usize, 0);
            assert!(SendMessageW(list, LB_GETTOPINDEX, 0, 0) > original);
            assert_eq!(snapshot(list).unwrap().opacity, 255);
            begin_sidebar_update(list, true);
            SendMessageW(list, WM_NCPAINT, 1, 0);
            sync(list, true, Some(true));
            end_sidebar_update(list);
            assert_eq!(snapshot(list).unwrap().opacity, 0);
            assert_eq!(IsWindowVisible(bar.overlay), 0);
            SendMessageW(list, WM_VSCROLL, SB_PAGEUP as usize, 0);
            assert_eq!(snapshot(list).unwrap().opacity, 255);
            let track = sidebar_track(list).unwrap();
            let x = (track.bounds.right - 2) as isize;
            let thumb = x | (((track.thumb_top + 5) as isize) << 16);
            SendMessageW(list, WM_LBUTTONDOWN, 1, thumb);
            assert!(snapshot(list).unwrap().dragging);
            SendMessageW(
                list,
                WM_MOUSEMOVE,
                1,
                x | (((track.bounds.bottom - 1) as isize) << 16),
            );
            SendMessageW(list, WM_LBUTTONUP, 0, x);
            assert!(!snapshot(list).unwrap().dragging);
            assert_eq!(
                SendMessageW(list, LB_GETTOPINDEX, 0, 0),
                track.max_top as isize
            );
            BARS.with(|v| {
                v.borrow_mut().get_mut(&list).unwrap().active =
                    Some(Instant::now() - Duration::from_millis(HOLD_MS + FADE_MS / 2))
            });
            animate(list);
            assert!((1..255).contains(&snapshot(list).unwrap().opacity));
            BARS.with(|v| {
                v.borrow_mut().get_mut(&list).unwrap().active =
                    Some(Instant::now() - Duration::from_millis(HOLD_MS + FADE_MS + 10))
            });
            animate(list);
            assert_eq!(snapshot(list).unwrap().opacity, 0);
            assert_eq!(KillTimer(bar.overlay, TIMER), 0);
            DestroyWindow(host);
            assert!(snapshot(list).is_none());
        }
    }
}
