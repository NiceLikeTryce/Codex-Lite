use super::*;
use appearance::MenuIcon;
use std::os::windows::process::CommandExt;
use windows_sys::Win32::{
    Graphics::Dwm::{
        DwmSetWindowAttribute, DWMNCRP_DISABLED, DWMNCRP_USEWINDOWSTYLE, DWMWA_NCRENDERING_POLICY,
    },
    System::{DataExchange::*, Memory::*},
    UI::{
        Controls::SetWindowTheme,
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
    },
};

const MENU_DATA: usize = 0x434d0000;
const MENU_SUBCLASS: usize = 154;
const MENU_BORDER_COLOR: u32 = 34; // DWMWA_BORDER_COLOR
const NO_BORDER: u32 = 0xfffffffe; // DWMWA_COLOR_NONE
const DEFAULT_BORDER: u32 = 0xffffffff; // DWMWA_COLOR_DEFAULT
const STAGED_MENU: windows_sys::core::PCWSTR = windows_sys::w!("CodexLiteStagedMenu");
#[derive(Clone)]
struct MenuRow {
    label: String,
    icon: MenuIcon,
    disabled: bool,
    divider: bool,
    submenu: bool,
}

struct MenuDrawing {
    rows: Vec<MenuRow>,
    menus: Vec<HMENU>,
    windows: Vec<H>,
    font: HFONT,
    dpi: i32,
    min_width: u32,
    upward_submenu: Option<(HMENU, u32, HMENU)>,
    anchor: H,
    selection: usize,
}
thread_local! {
    static DRAWING: RefCell<Option<MenuDrawing>> = const { RefCell::new(None) };
}

fn menu_row(data: usize) -> Option<(MenuRow, HFONT, i32, u32)> {
    let index = data.checked_sub(MENU_DATA)?;
    DRAWING.with(|state| {
        let state = state.borrow();
        let drawing = state.as_ref()?;
        Some((
            drawing.rows.get(index)?.clone(),
            drawing.font,
            drawing.dpi,
            drawing.min_width,
        ))
    })
}

pub unsafe fn measure(owner: H, info: isize) -> bool {
    let item = &mut *(info as *mut MEASUREITEMSTRUCT);
    if item.CtlType != ODT_MENU {
        return false;
    }
    let Some((row, font, dpi, min_width)) = menu_row(item.itemData) else {
        return false;
    };
    let px = |value| value * dpi / 96;
    let dc = GetDC(owner);
    let mut size: SIZE = zeroed();
    if dc != 0 {
        let old = SelectObject(dc, font);
        let label = wide(&row.label);
        GetTextExtentPoint32W(dc, label.as_ptr(), label.len() as i32 - 1, &mut size);
        SelectObject(dc, old);
        ReleaseDC(owner, dc);
    }
    item.itemWidth = ((size.cx + px(86)).max(px(185)) as u32).max(min_width);
    item.itemHeight = if row.divider {
        px(9)
    } else {
        px(31).max(size.cy + px(10))
    } as u32;
    true
}

pub unsafe fn draw(info: isize) -> bool {
    let item = &*(info as *const DRAWITEMSTRUCT);
    if item.CtlType != ODT_MENU {
        return false;
    }
    let Some((row, font, dpi, _)) = menu_row(item.itemData) else {
        return false;
    };
    let state = item.itemState;
    appearance::draw_chat_menu(
        item.hDC,
        item.rcItem,
        font,
        dpi,
        &row.label,
        row.icon,
        row.divider,
        row.disabled,
        row.submenu,
        state & ODS_SELECTED != 0,
    );
    true
}

pub unsafe fn add_row(
    menu: HMENU,
    id: usize,
    label: &str,
    glyph: &'static str,
    disabled: bool,
    submenu: HMENU,
) {
    add_icon_row(menu, id, label, MenuIcon::Glyph(glyph), disabled, submenu);
}

pub unsafe fn add_upward_submenu(menu: HMENU, label: &str, icon: MenuIcon, submenu: HMENU) {
    let index = GetMenuItemCount(menu) as u32;
    add_icon_row(menu, 0, label, icon, false, submenu);
    DRAWING.with(|drawing| {
        drawing.borrow_mut().as_mut().unwrap().upward_submenu = Some((menu, index, submenu));
    });
}

unsafe fn window_menu(window: H) -> Option<HMENU> {
    let mut info = MENUBARINFO {
        cbSize: size_of::<MENUBARINFO>() as u32,
        ..zeroed()
    };
    (GetMenuBarInfo(window, OBJID_CLIENT, 0, &mut info) != 0).then_some(info.hMenu)
}

fn is_primary_menu(menu: HMENU) -> bool {
    DRAWING.with(|slot| {
        slot.borrow()
            .as_ref()
            .is_some_and(|drawing| drawing.menus.first() == Some(&menu))
    })
}

unsafe fn set_system_menu_frame(window: H, use_system: bool) {
    let policy = if use_system {
        DWMNCRP_USEWINDOWSTYLE
    } else {
        DWMNCRP_DISABLED
    };
    let border = if use_system {
        DEFAULT_BORDER
    } else {
        NO_BORDER
    };
    DwmSetWindowAttribute(
        window,
        DWMWA_NCRENDERING_POLICY as u32,
        (&policy as *const i32).cast(),
        size_of::<i32>() as u32,
    );
    DwmSetWindowAttribute(
        window,
        MENU_BORDER_COLOR,
        (&border as *const u32).cast(),
        size_of::<u32>() as u32,
    );
    let style = if use_system {
        std::ptr::null()
    } else {
        windows_sys::w!("")
    };
    SetWindowTheme(window, style, style);
}

unsafe extern "system" fn find_menu_window(code: i32, w: usize, l: isize) -> isize {
    if code == HC_ACTION as i32 {
        let message = &*(l as *const CWPSTRUCT);
        if message.message == WM_WINDOWPOSCHANGING {
            let window = message.hwnd;
            if let Some(menu) = window_menu(window) {
                let attached = DRAWING.with(|slot| {
                    let mut state = slot.borrow_mut();
                    if let Some(state) = state.as_mut().filter(|menu_style| {
                        menu_style.menus.contains(&menu) && !menu_style.windows.contains(&window)
                    }) {
                        if SetWindowSubclass(window, Some(menu_window_proc), MENU_SUBCLASS, 0) != 0
                        {
                            state.windows.push(window);
                            return true;
                        }
                    }
                    false
                });
                if attached {
                    // Win32 paints cascades itself. Staging a cascade at zero opacity
                    // can leave its rows invisible after the native open animation.
                    if is_primary_menu(menu) {
                        stage_menu(window);
                    }
                    set_system_menu_frame(window, false);
                }
            }
        }
    }
    CallNextHookEx(0, code, w, l)
}

unsafe fn stage_menu(window: H) {
    if GetPropW(window, STAGED_MENU) == 1 {
        return;
    }
    let style = GetWindowLongPtrW(window, GWL_EXSTYLE);
    let layered = WS_EX_LAYERED as isize;
    let managed = GetPropW(window, STAGED_MENU) != 0;
    if !managed && style & layered != 0 {
        return;
    }
    if !managed {
        SetWindowLongPtrW(window, GWL_EXSTYLE, style | layered);
    }
    if SetLayeredWindowAttributes(window, 0, 0, LWA_ALPHA) != 0
        && SetPropW(window, STAGED_MENU, 1) != 0
    {
        return;
    }
    RemovePropW(window, STAGED_MENU);
    SetWindowLongPtrW(window, GWL_EXSTYLE, style & !layered);
}

unsafe fn reveal_menu(window: H) {
    if GetPropW(window, STAGED_MENU) != 1 || IsWindowVisible(window) == 0 {
        return;
    }
    SetPropW(window, STAGED_MENU, 2);
    RedrawWindow(
        window,
        std::ptr::null(),
        0,
        RDW_INVALIDATE | RDW_ERASE | RDW_FRAME | RDW_UPDATENOW,
    );
    GdiFlush();
    if SetLayeredWindowAttributes(window, 0, 255, LWA_ALPHA) == 0 {
        remove_menu_layer(window);
    }
}

unsafe fn remove_menu_layer(window: H) {
    if RemovePropW(window, STAGED_MENU) != 0 {
        let style = GetWindowLongPtrW(window, GWL_EXSTYLE);
        SetWindowLongPtrW(window, GWL_EXSTYLE, style & !(WS_EX_LAYERED as isize));
    }
}

unsafe fn align_upward_submenu(window: H, position: &mut WINDOWPOS) {
    let menus = DRAWING.with(|drawing| drawing.borrow().as_ref()?.upward_submenu);
    let Some((parent, index, submenu)) = menus else {
        return;
    };
    if window_menu(window) != Some(submenu) {
        return;
    }
    let mut row: RECT = zeroed();
    let mut menu: RECT = zeroed();
    if GetMenuItemRect(0, parent, index, &mut row) != 0 && GetWindowRect(window, &mut menu) != 0 {
        let monitor = MonitorFromRect(&row, MONITOR_DEFAULTTONEAREST);
        let mut bounds = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..zeroed()
        };
        if GetMonitorInfoW(monitor, &mut bounds) != 0 {
            let height = if position.flags & SWP_NOSIZE == 0 {
                position.cy
            } else {
                menu.bottom - menu.top
            };
            // Keep Windows' chosen side. Move only the submenu's vertical position.
            position.y = (row.bottom - height).max(bounds.rcWork.top);
        }
    }
}

unsafe fn menu_region(window: H, width: i32, height: i32) -> HRGN {
    let diameter = popup::px(window, 20).min(width).min(height);
    CreateRoundRectRgn(0, 0, width, height, diameter, diameter)
}

unsafe fn paint_menu_edges(window: H, dc: HDC) -> bool {
    let mut bounds: RECT = zeroed();
    let mut client: RECT = zeroed();
    if GetWindowRect(window, &mut bounds) == 0 || GetClientRect(window, &mut client) == 0 {
        return false;
    }
    MapWindowPoints(window, 0, (&mut client as *mut RECT).cast(), 2);
    OffsetRect(&mut client, -bounds.left, -bounds.top);
    let saved = SaveDC(dc);
    if saved == 0 {
        return false;
    }
    ExcludeClipRect(dc, client.left, client.top, client.right, client.bottom);
    let region = menu_region(
        window,
        bounds.right - bounds.left,
        bounds.bottom - bounds.top,
    );
    let mut painted = false;
    if region != 0 {
        let brush = CreateSolidBrush(theme::color(appearance::SURFACE));
        if brush != 0 {
            painted = FillRgn(dc, region, brush) != 0;
            DeleteObject(brush);
        }
        DeleteObject(region);
    }
    RestoreDC(dc, saved);
    painted
}

unsafe extern "system" fn menu_window_proc(
    window: H,
    message: u32,
    w: usize,
    l: isize,
    id: usize,
    previous_size: usize,
) -> isize {
    match message {
        WM_NCDESTROY => {
            RemovePropW(window, STAGED_MENU);
            RemoveWindowSubclass(window, Some(menu_window_proc), id);
            DRAWING.with(|slot| {
                if let Some(state) = slot.borrow_mut().as_mut() {
                    state.windows.retain(|&entry| entry != window);
                }
            });
        }
        WM_WINDOWPOSCHANGING if l != 0 => {
            let position = &mut *(l as *mut WINDOWPOS);
            if position.flags & SWP_SHOWWINDOW != 0
                && (GetPropW(window, STAGED_MENU) == 0 || IsWindowVisible(window) == 0)
                && window_menu(window).is_some_and(is_primary_menu)
            {
                stage_menu(window);
            }
            if position.flags & (SWP_NOMOVE | SWP_SHOWWINDOW) == SWP_SHOWWINDOW {
                align_upward_submenu(window, position);
            }
            if position.flags & SWP_NOSIZE == 0 {
                shape_menu(window, id, previous_size, position.cx, position.cy);
            } else if position.flags & SWP_SHOWWINDOW != 0 {
                let mut bounds: RECT = zeroed();
                if GetWindowRect(window, &mut bounds) != 0 {
                    shape_menu(
                        window,
                        id,
                        previous_size,
                        bounds.right - bounds.left,
                        bounds.bottom - bounds.top,
                    );
                }
            }
        }
        WM_WINDOWPOSCHANGED | WM_PAINT if GetPropW(window, STAGED_MENU) == 1 => {
            let result = DefSubclassProc(window, message, w, l);
            reveal_menu(window);
            return result;
        }
        WM_NCPAINT => {
            let dc = GetWindowDC(window);
            if dc != 0 {
                let painted = paint_menu_edges(window, dc);
                ReleaseDC(window, dc);
                if painted {
                    return 0;
                }
            }
        }
        WM_PRINT if w != 0 && l & PRF_NONCLIENT as isize != 0 => {
            if paint_menu_edges(window, w as HDC) {
                let remaining = l & !(PRF_NONCLIENT as isize);
                return if remaining != 0 {
                    DefSubclassProc(window, message, w, remaining)
                } else {
                    0
                };
            }
        }
        _ => {}
    }
    DefSubclassProc(window, message, w, l)
}

unsafe fn shape_menu(window: H, id: usize, previous_size: usize, width: i32, height: i32) {
    if width <= 0 || height <= 0 {
        return;
    }
    let size = ((width as usize) << 16) | height as usize;
    if size == previous_size {
        return;
    }
    let region = menu_region(window, width, height);
    if region == 0 {
        return;
    }
    // Publish the size before SetWindowRgn sends nested position messages.
    // The pending show or resize paints the menu once, after clipping is ready.
    if SetWindowSubclass(window, Some(menu_window_proc), id, size) == 0 {
        DeleteObject(region);
    } else if SetWindowRgn(window, region, 0) == 0 {
        DeleteObject(region);
        SetWindowSubclass(window, Some(menu_window_proc), id, previous_size);
    }
}

#[cfg(test)]
#[test]
fn dropdown_shape_is_ready_before_the_first_show() {
    unsafe {
        let window = CreateWindowExW(
            0,
            wide("STATIC").as_ptr(),
            std::ptr::null(),
            WS_POPUP,
            0,
            0,
            40,
            30,
            0,
            0,
            0,
            std::ptr::null(),
        );
        assert_ne!(window, 0);
        assert_ne!(
            SetWindowSubclass(window, Some(menu_window_proc), MENU_SUBCLASS, 0),
            0
        );
        let mut proposed = WINDOWPOS {
            hwnd: window,
            cx: 180,
            cy: 90,
            flags: SWP_SHOWWINDOW | SWP_NOMOVE | SWP_NOZORDER,
            ..zeroed()
        };
        SendMessageW(
            window,
            WM_WINDOWPOSCHANGING,
            0,
            &mut proposed as *mut _ as isize,
        );
        assert_eq!(IsWindowVisible(window), 0);
        let region = CreateRectRgn(0, 0, 0, 0);
        assert!(GetWindowRgn(window, region) > NULLREGION as i32);
        assert_eq!(PtInRegion(region, 0, 0), 0);
        assert_ne!(PtInRegion(region, 172, 84), 0);
        DeleteObject(region);
        DestroyWindow(window);
    }
}

#[cfg(test)]
#[test]
fn reasoning_submenu_uses_native_cascade_and_opens_upward() {
    use std::cell::Cell;

    thread_local! {
        static PROBE: Cell<(HMENU, HMENU, u32)> = const { Cell::new((0, 0, 0)) };
        static RESULT: Cell<Option<(RECT, RECT, bool, bool)>> = const { Cell::new(None) };
    }
    unsafe fn rounded(menu: HMENU, cascade: bool) -> bool {
        let window = DRAWING.with(|slot| {
            slot.borrow()
                .as_ref()?
                .windows
                .iter()
                .copied()
                .find(|&window| window_menu(window) == Some(menu))
        });
        let Some(window) = window else {
            return false;
        };
        let mut opacity = 0;
        let revealed = GetLayeredWindowAttributes(
            window,
            std::ptr::null_mut(),
            &mut opacity,
            std::ptr::null_mut(),
        ) != 0
            && opacity == 255;
        if !revealed && !cascade {
            eprintln!(
                "Menu opacity {opacity}, staged state {}, style {:x}",
                GetPropW(window, STAGED_MENU),
                GetWindowLongPtrW(window, GWL_EXSTYLE)
            );
        }
        let region = CreateRectRgn(0, 0, 0, 0);
        let mut bounds: RECT = zeroed();
        let valid = GetWindowRgn(window, region) != 0
            && GetRgnBox(region, &mut bounds) > NULLREGION as i32
            && PtInRegion(region, bounds.left, bounds.top) == 0
            && PtInRegion(region, bounds.right - 1, bounds.bottom - 1) == 0
            && PtInRegion(region, bounds.right / 2, bounds.bottom / 2) != 0;
        let mut window_bounds: RECT = zeroed();
        GetWindowRect(window, &mut window_bounds);
        let width = window_bounds.right - window_bounds.left;
        let height = window_bounds.bottom - window_bounds.top;
        let screen = GetDC(0);
        let dc = CreateCompatibleDC(screen);
        let bitmap = CreateCompatibleBitmap(screen, width, height);
        let previous = SelectObject(dc, bitmap);
        SendMessageW(window, WM_PRINT, dc as usize, PRF_NONCLIENT as isize);
        let surface = theme::color(appearance::SURFACE);
        let edges = [
            (bounds.right / 2, bounds.top),
            (bounds.right - 1, bounds.bottom / 2),
            (bounds.right / 2, bounds.bottom - 1),
            (bounds.left, bounds.bottom / 2),
        ]
        .map(|(x, y)| GetPixel(dc, x, y));
        let flat_edges = edges == [surface; 4];
        if !flat_edges {
            eprintln!("Menu edges {edges:x?}; expected surface {surface:x}");
        }
        SelectObject(dc, previous);
        DeleteObject(bitmap);
        DeleteDC(dc);
        ReleaseDC(0, screen);
        DeleteObject(region);
        let visible = if cascade {
            GetWindowLongPtrW(window, GWL_EXSTYLE) & WS_EX_LAYERED as isize == 0
                && GetPropW(window, STAGED_MENU) == 0
        } else {
            revealed
        };
        valid && flat_edges && visible
    }
    unsafe extern "system" fn poll(owner: H, _: u32, _: usize, _: u32) {
        PROBE.with(|probe| {
            let (parent, submenu, ticks) = probe.get();
            let mut row: RECT = zeroed();
            let mut first: RECT = zeroed();
            let mut last: RECT = zeroed();
            probe.set((parent, submenu, ticks + 1));
            if ticks >= 15 {
                EndMenu();
                KillTimer(owner, 1);
            } else if RESULT.get().is_none()
                && GetMenuItemRect(0, parent, 0, &mut row) != 0
                && GetMenuItemRect(0, submenu, 0, &mut first) != 0
                && GetMenuItemRect(0, submenu, 2, &mut last) != 0
            {
                first.bottom = last.bottom;
                RESULT.set(Some((row, first, rounded(parent, false), rounded(submenu, true))));
                PostThreadMessageW(
                    GetWindowThreadProcessId(owner, std::ptr::null_mut()),
                    WM_KEYDOWN,
                    0x0d,
                    0,
                );
            } else {
                let thread = GetWindowThreadProcessId(owner, std::ptr::null_mut());
                if let Some(&key) = [0x28, 0x27].get(ticks as usize) {
                    PostThreadMessageW(thread, WM_KEYDOWN, key, 0);
                }
            }
        });
    }
    unsafe {
        let owner = CreateWindowExW(
            0,
            wide("STATIC").as_ptr(),
            std::ptr::null(),
            WS_POPUP,
            0,
            0,
            32,
            32,
            0,
            0,
            0,
            std::ptr::null(),
        );
        assert_ne!(owner, 0);
        let x = GetSystemMetrics(SM_CXSCREEN) / 2;
        let y = GetSystemMetrics(SM_CYSCREEN) / 2;
        let id = popup_at(
            owner,
            POINT { x, y },
            TPM_BOTTOMALIGN | TPM_NOANIMATION,
            0,
            |menu| {
                let submenu = CreatePopupMenu();
                for (id, name) in [(1, "High"), (2, "Medium"), (3, "Low")] {
                    add_row(submenu, id, name, "", false, 0);
                }
                add_upward_submenu(menu, "Reasoning effort", MenuIcon::Reasoning, submenu);
                add_row(menu, 4, "Model", "", false, 0);
                PROBE.set((menu, submenu, 0));
                assert_ne!(SetTimer(owner, 1, 40, Some(poll)), 0);
            },
        );
        KillTimer(owner, 1);
        DestroyWindow(owner);
        let (row, submenu, parent_rounded, submenu_rounded) = RESULT
            .get()
            .expect("keyboard navigation opened the submenu");
        assert!(
            submenu.top < row.top,
            "submenu top {} should start above the parent row {}",
            submenu.top,
            row.top
        );
        assert!(
            (submenu.bottom - row.bottom).abs() <= 8,
            "submenu bottom should align with the parent row"
        );
        assert!(
            parent_rounded,
            "the model picker has rounded corners and borderless edges"
        );
        assert!(
            submenu_rounded,
            "the reasoning submenu has rounded corners and borderless edges"
        );
        assert_eq!(id, 1);
    }
}

pub unsafe fn add_icon_row(
    menu: HMENU,
    id: usize,
    label: &str,
    icon: MenuIcon,
    disabled: bool,
    submenu: HMENU,
) {
    let row = MenuRow {
        label: label.to_owned(),
        icon,
        disabled,
        divider: label.is_empty(),
        submenu: submenu != 0,
    };
    let data = DRAWING.with(|state| {
        let mut state = state.borrow_mut();
        let drawing = state.as_mut().expect("menu drawing is registered");
        let data = MENU_DATA + drawing.rows.len();
        drawing.rows.push(row);
        data
    });
    let mut caption = wide(label);
    let mut info: MENUITEMINFOW = zeroed();
    info.cbSize = std::mem::size_of::<MENUITEMINFOW>() as u32;
    info.fMask = MIIM_FTYPE | MIIM_ID | MIIM_DATA | MIIM_STATE | MIIM_STRING;
    info.fType = MFT_OWNERDRAW;
    info.fState = if disabled || label.is_empty() {
        MFS_DISABLED
    } else {
        MFS_ENABLED
    };
    info.wID = id as u32;
    info.dwItemData = data;
    info.dwTypeData = caption.as_mut_ptr();
    if submenu != 0 {
        info.fMask |= MIIM_SUBMENU;
        info.hSubMenu = submenu;
    }
    if InsertMenuItemW(menu, GetMenuItemCount(menu) as u32, 1, &info) != 0 && submenu != 0 {
        DRAWING.with(|state| state.borrow_mut().as_mut().unwrap().menus.push(submenu));
    }
}

pub unsafe fn themed_popup(owner: H, anchor: H, flags: u32, populate: impl FnOnce(HMENU)) -> usize {
    themed_popup_width(owner, anchor, flags, 0, populate)
}

pub unsafe fn themed_popup_width(
    owner: H,
    anchor: H,
    flags: u32,
    min_width: u32,
    populate: impl FnOnce(HMENU),
) -> usize {
    let mut bounds: RECT = zeroed();
    GetWindowRect(anchor, &mut bounds);
    let x = if flags & TPM_RIGHTALIGN != 0 {
        bounds.right
    } else {
        bounds.left
    };
    let y = if flags & TPM_BOTTOMALIGN != 0 {
        bounds.top - 4
    } else {
        bounds.bottom + 4
    };
    track_popup(owner, anchor, POINT { x, y }, flags, min_width, populate)
}

pub unsafe fn popup_at(
    owner: H,
    point: POINT,
    flags: u32,
    min_width: u32,
    populate: impl FnOnce(HMENU),
) -> usize {
    track_popup(owner, 0, point, flags, min_width, populate)
}

unsafe fn selected_menu_command(drawing: &MenuDrawing, message: &MSG) -> Option<usize> {
    let pointer = match message.message {
        WM_LBUTTONUP | WM_RBUTTONUP => Some(message.pt),
        WM_KEYDOWN if message.wParam == VK_RETURN as usize => None,
        _ => return None,
    };

    // The latest visible cascade owns keyboard selection and is painted above its parent.
    for &window in drawing.windows.iter().rev() {
        if IsWindowVisible(window) == 0 {
            continue;
        }
        let Some(menu) = window_menu(window) else {
            continue;
        };
        let index = match pointer {
            Some(point) => MenuItemFromPoint(window, menu, point),
            None => (0..GetMenuItemCount(menu))
                .find(|&index| GetMenuState(menu, index as u32, MF_BYPOSITION) & MF_HILITE != 0)
                .unwrap_or(-1),
        };
        if index < 0 {
            continue;
        }
        let state = GetMenuState(menu, index as u32, MF_BYPOSITION);
        if state & (MF_HILITE | MF_DISABLED | MF_GRAYED | MF_POPUP | MF_SEPARATOR) != MF_HILITE {
            return None;
        }
        let command = GetMenuItemID(menu, index);
        return (command != 0 && command != u32::MAX).then_some(command as usize);
    }
    None
}

unsafe extern "system" fn filter_popup_input(code: i32, w: usize, l: isize) -> isize {
    if code == MSGF_MENU as i32 && l != 0 {
        let message = &*(l as *const MSG);
        if matches!(message.message, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK) {
            let anchor =
                DRAWING.with(|state| state.borrow().as_ref().map_or(0, |drawing| drawing.anchor));
            let mut bounds: RECT = zeroed();
            if anchor != 0
                && GetWindowRect(anchor, &mut bounds) != 0
                && PtInRect(&bounds, message.pt) != 0
                && EndMenu() != 0
            {
                return 1;
            }
        }
        let selection = DRAWING.with(|slot| {
            let slot = slot.borrow();
            selected_menu_command(slot.as_ref()?, message)
        });
        if let Some(command) = selection {
            // Accept the command as the menu closes. Native selection fades can
            // flash Windows' highlight over our owner-drawn menu colors.
            if EndMenu() != 0 {
                DRAWING.with(|slot| {
                    if let Some(drawing) = slot.borrow_mut().as_mut() {
                        drawing.selection = command;
                    }
                });
                return 1;
            }
        }
    }
    CallNextHookEx(0, code, w, l)
}

unsafe fn track_popup(
    owner: H,
    anchor: H,
    point: POINT,
    flags: u32,
    min_width: u32,
    populate: impl FnOnce(HMENU),
) -> usize {
    let menu = CreatePopupMenu();
    if menu == 0 {
        return 0;
    }
    let dpi = windows_sys::Win32::UI::HiDpi::GetDpiForWindow(owner).max(96) as i32;
    let font = popup::content_font(owner);
    let previous = DRAWING.replace(Some(MenuDrawing {
        rows: Vec::new(),
        menus: vec![menu],
        windows: Vec::new(),
        font,
        dpi,
        min_width,
        upward_submenu: None,
        anchor,
        selection: 0,
    }));
    populate(menu);
    let thread = GetWindowThreadProcessId(owner, std::ptr::null_mut());
    let hook = SetWindowsHookExW(WH_CALLWNDPROC, Some(find_menu_window), 0, thread);
    let input_hook = SetWindowsHookExW(WH_MSGFILTER, Some(filter_popup_input), 0, thread);
    let background = CreateSolidBrush(theme::color(appearance::SURFACE));
    let mut style: MENUINFO = zeroed();
    style.cbSize = std::mem::size_of::<MENUINFO>() as u32;
    style.fMask = MIM_BACKGROUND | MIM_APPLYTOSUBMENUS;
    style.hbrBack = background;
    SetMenuInfo(menu, &style);
    let mut result = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NOANIMATION | flags,
        point.x,
        point.y,
        0,
        owner,
        std::ptr::null(),
    );
    if hook != 0 {
        UnhookWindowsHookEx(hook);
    }
    if input_hook != 0 {
        UnhookWindowsHookEx(input_hook);
    }
    if let Some(drawing) = DRAWING.replace(previous) {
        if drawing.selection != 0 {
            result = drawing.selection as i32;
        }
        for window in drawing.windows {
            if RemoveWindowSubclass(window, Some(menu_window_proc), MENU_SUBCLASS) != 0 {
                if IsWindowVisible(window) != 0 {
                    ShowWindow(window, SW_HIDE);
                }
                SetWindowRgn(window, 0, 0);
                remove_menu_layer(window);
                set_system_menu_frame(window, true);
            }
        }
    }
    DestroyMenu(menu);
    DeleteObject(background);
    DeleteObject(font);
    result as usize
}

#[cfg(test)]
#[test]
fn clicking_dropdown_anchor_dismisses_each_open_menu() {
    use std::cell::Cell;
    thread_local! {
        static HANDLED: Cell<bool> = const { Cell::new(false) };
    }
    unsafe extern "system" fn click(owner: H, _: u32, timer: usize, _: u32) {
        KillTimer(owner, timer);
        let mut bounds: RECT = zeroed();
        GetWindowRect(owner, &mut bounds);
        let mut message = MSG {
            hwnd: owner,
            message: WM_LBUTTONDOWN,
            pt: POINT {
                x: bounds.left + 4,
                y: bounds.top + 4,
            },
            ..zeroed()
        };
        HANDLED.set(CallMsgFilterW(&mut message, MSGF_MENU as i32) != 0);
        if !HANDLED.get() {
            EndMenu();
        }
    }
    unsafe {
        let owner = CreateWindowExW(
            0,
            wide("STATIC").as_ptr(),
            std::ptr::null(),
            WS_POPUP,
            80,
            80,
            100,
            30,
            0,
            0,
            0,
            std::ptr::null(),
        );
        assert_ne!(owner, 0);
        for _ in 0..2 {
            HANDLED.set(false);
            let choice = themed_popup(owner, owner, TPM_NOANIMATION, |menu| {
                add_row(menu, 1, "Choice", "", false, 0);
                assert_ne!(SetTimer(owner, 1, 40, Some(click)), 0);
            });
            assert_eq!(choice, 0);
            assert!(HANDLED.get());
        }
        DestroyWindow(owner);
    }
}

#[cfg(test)]
#[test]
fn themed_menus_accept_mouse_and_keyboard_selection_without_native_fade() {
    use std::cell::Cell;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_DOWN, VK_RIGHT};

    thread_local! {
        static CASE: Cell<(HMENU, u32, u32)> = const { Cell::new((0, 0, 0)) };
    }

    unsafe extern "system" fn poll(owner: H, _: u32, timer: usize, _: u32) {
        let (menu, attempt, input) = CASE.get();
        let thread = GetWindowThreadProcessId(owner, std::ptr::null_mut());
        if attempt == 12 {
            KillTimer(owner, timer);
            EndMenu();
            return;
        }
        CASE.set((menu, attempt + 1, input));
        if attempt == 0 {
            PostThreadMessageW(thread, WM_KEYDOWN, VK_DOWN as usize, 0);
        } else if attempt == 1
            && DRAWING.with(|slot| slot.borrow().as_ref().unwrap().menus.len() > 1)
        {
            PostThreadMessageW(thread, WM_KEYDOWN, VK_RIGHT as usize, 0);
        } else {
            let mut row: RECT = zeroed();
            if GetMenuItemRect(0, menu, 0, &mut row) == 0
                || GetMenuState(menu, 0, MF_BYPOSITION) & MF_HILITE == 0
            {
                return;
            }
            let mut message = MSG {
                message: input,
                wParam: if input == WM_KEYDOWN { VK_RETURN as usize } else { 0 },
                pt: POINT { x: (row.left + row.right) / 2, y: (row.top + row.bottom) / 2 },
                ..zeroed()
            };
            CallMsgFilterW(&mut message, MSGF_MENU as i32);
        }
    }

    unsafe {
        let owner = CreateWindowExW(
            0, wide("STATIC").as_ptr(), std::ptr::null(), WS_POPUP,
            0, 0, 32, 32, 0, 0, 0, std::ptr::null(),
        );
        assert_ne!(owner, 0);
        let point = POINT {
            x: GetSystemMetrics(SM_CXSCREEN) / 3,
            y: GetSystemMetrics(SM_CYSCREEN) / 2,
        };
        for (preset, theme_name) in theme::PRESETS.iter().enumerate() {
            let mut palette = theme::current();
            palette.apply_preset(preset);
            theme::test_palette(palette);
            for (kind, input) in [
                ("Reasoning effort", WM_KEYDOWN),
                ("Copy", WM_LBUTTONUP),
                ("More models", WM_RBUTTONUP),
                ("Main menu", WM_LBUTTONUP),
            ] {
                let result = popup_at(owner, point, TPM_BOTTOMALIGN, 0, |menu| {
                    let selection = if kind == "Main menu" { menu } else { CreatePopupMenu() };
                    add_row(selection, 17, "First option", "", false, 0);
                    add_row(selection, 18, "Second option", "", false, 0);
                    if kind == "Reasoning effort" {
                        add_upward_submenu(menu, kind, MenuIcon::Reasoning, selection);
                    } else if selection != menu {
                        add_row(menu, 0, kind, "", false, selection);
                    }
                    CASE.set((selection, 0, input));
                    assert_ne!(SetTimer(owner, 1, 35, Some(poll)), 0);
                });
                KillTimer(owner, 1);
                assert_eq!(result, 17, "{theme_name}, {kind}");
            }
        }
        DestroyWindow(owner);
    }
}

pub unsafe fn edit_popup(edit: H, coords: isize) {
    let mut point = POINT {
        x: coords as i16 as i32,
        y: (coords >> 16) as i16 as i32,
    };
    if coords == -1 {
        point = POINT { x: 8, y: 20 };
        ClientToScreen(edit, &mut point);
    }
    let read_only = GetWindowLongPtrW(edit, GWL_STYLE) & ES_READONLY as isize != 0;
    let (mut first, mut last) = (0u32, 0u32);
    SendMessageW(
        edit,
        EM_GETSEL,
        &mut first as *mut _ as usize,
        &mut last as *mut _ as isize,
    );
    let selected = first != last;
    let can_paste = IsClipboardFormatAvailable(13) != 0 || IsClipboardFormatAvailable(1) != 0;
    let actions = [
        (
            "Undo",
            WM_UNDO,
            read_only || SendMessageW(edit, EM_CANUNDO, 0, 0) == 0,
        ),
        ("Cut", WM_CUT, read_only || !selected),
        ("Copy", WM_COPY, !selected),
        ("Paste", WM_PASTE, read_only || !can_paste),
        ("Delete", WM_CLEAR, read_only || !selected),
        ("Select all", EM_SETSEL, GetWindowTextLengthW(edit) == 0),
    ];
    let command = popup_at(GetParent(edit), point, 0, 0, |menu| {
        for (label, id, disabled) in actions {
            add_row(menu, id as usize, label, "", disabled, 0);
        }
    });
    if command == EM_SETSEL as usize {
        SendMessageW(edit, EM_SETSEL, 0, -1);
    } else if command != 0 {
        SendMessageW(edit, command as u32, 0, 0);
    }
}

#[cfg(test)]
#[test]
fn menu_rows_are_measured_at_the_configured_content_size() {
    unsafe {
        let menu = CreatePopupMenu();
        let size = |font_size| {
            let mut settings = theme::current();
            settings.general.content_font = font_size;
            theme::test_palette(settings);
            let font = popup::content_font(0);
            let previous = DRAWING.replace(Some(MenuDrawing {
                rows: Vec::new(),
                menus: vec![menu],
                windows: Vec::new(),
                font,
                dpi: 96,
                min_width: 0,
                upward_submenu: None,
                anchor: 0,
                selection: 0,
            }));
            add_row(menu, 1, "WWWWWWWWWWWWWWWWWWWW", "", false, 0);
            let mut measurement = MEASUREITEMSTRUCT {
                CtlType: ODT_MENU,
                itemData: MENU_DATA,
                ..zeroed()
            };
            assert!(measure(0, (&mut measurement as *mut _) as isize));
            DRAWING.replace(previous);
            DeleteObject(font);
            measurement.itemWidth
        };
        assert!(size(26) > size(12));
        DestroyMenu(menu);
    }
}

pub(crate) unsafe fn copy(owner: H, value: &str) -> bool {
    let data = wide(value);
    let block = GlobalAlloc(GMEM_MOVEABLE, data.len() * 2);
    if block.is_null() {
        return false;
    }
    let ptr = GlobalLock(block);
    if ptr.is_null() {
        GlobalFree(block);
        return false;
    }
    std::ptr::copy_nonoverlapping(data.as_ptr(), ptr.cast::<u16>(), data.len());
    GlobalUnlock(block);
    if OpenClipboard(owner) == 0 {
        GlobalFree(block);
        return false;
    }
    let ok = EmptyClipboard() != 0 && SetClipboardData(13, block as isize) != 0;
    CloseClipboard();
    if !ok {
        GlobalFree(block);
    }
    ok
}
impl App {
    pub fn rename_from_sidebar(&mut self, id: &str, previous: &str) {
        let Some(values) = form::show(
            self.w,
            "Rename chat",
            vec![form::Field::text("Chat name", previous)],
        ) else {
            return;
        };
        let title = values[0].trim();
        if !title.is_empty() && title != previous {
            self.req(
                Pending::Rename(id.to_owned(), title.to_owned()),
                "thread/name/set",
                json!({"threadId":id,"name":title}),
            );
        }
    }
    pub fn finish_title(&mut self, save: bool) {
        unsafe {
            if GetWindowLongPtrW(self.title_edit, GWL_STYLE) & WS_VISIBLE as isize == 0 {
                return;
            }
            let title = text(self.title_edit);
            let title = title.trim();
            ShowWindow(self.title_edit, SW_HIDE);
            ShowWindow(self.heading, SW_SHOWNA);
            if save && !title.is_empty() && title != text(self.heading) && !self.selected.is_empty()
            {
                self.req(
                    Pending::Rename(self.selected.clone(), title.to_owned()),
                    "thread/name/set",
                    json!({"threadId":self.selected,"name":title}),
                );
            }
        }
    }
    unsafe fn desktop_actions(&self, action: &str) {
        let link = format!("codex://threads/{}", self.selected);
        if windows_sys::Win32::UI::Shell::ShellExecuteW(
            self.w,
            wide("open").as_ptr(),
            wide(&link).as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        ) <= 32
        {
            self.info("Could not open the installed Codex desktop app.");
            return;
        }
        let shell = std::env::var_os("SystemRoot")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::path::PathBuf::from(r"C:\Windows"))
            .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
        let launch = std::process::Command::new(shell)
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                include_str!("desktop-menu.ps1"),
            ])
            .env("CODEX_LITE_MENU_TITLE", text(self.heading))
            .env("CODEX_LITE_MENU_ACTION", action)
            .creation_flags(0x08000000)
            .spawn();
        if launch.is_err() {
            self.info("Click the chat title in the Codex desktop window.")
        }
    }
    pub unsafe fn chat_menu(&mut self) {
        let selected = themed_popup(self.w, self.heading, 0, |menu| {
            let add =
                |menu, id, label, glyph, disabled| add_row(menu, id, label, glyph, disabled, 0);
            let has_chat = !self.selected.is_empty() && !self.loading;
            let inactive = self.busy || self.loading;
            add(menu, NEW, "New chat", "+", !self.can_new_chat());
            add(menu, REFRESH_CHAT, "Refresh", "↻", !self.online);
            if has_chat {
                add(menu, 2010, "", "", true);
                add_icon_row(
                    menu,
                    1,
                    if self.groups.pins.contains(&self.selected) {
                        "Unpin chat"
                    } else {
                        "Pin chat"
                    },
                    MenuIcon::Pin,
                    false,
                    0,
                );
                add(menu, 2, "Rename chat…", "✎", inactive);
                add(
                    menu,
                    DIFF,
                    if self.diff_mode {
                        "Show conversation"
                    } else {
                        "Show file changes"
                    },
                    "≡",
                    false,
                );

                let copies = CreatePopupMenu();
                if copies != 0 {
                    add(copies, 3, "Chat link", "↗", false);
                    add(copies, 4, "Working directory", "▱", false);
                    add(copies, 5, "Conversation as Markdown", "≡", false);
                    add_row(menu, 2012, "Copy", "□", false, copies);
                }

                add(menu, 6, "Fork chat", "⑂", inactive);
                add(menu, 11, "Codex scheduled tasks…", "◷", false);
                add(menu, 13, "Lite Windows schedule…", "◷", false);
                add(menu, 12, "Move to project…", "▱", false);
                add(menu, 7, "Open in new window", "↗", inactive);
                add(menu, 8, "Full menu in Codex…", "⋯", false);
                add(menu, 2011, "", "", true);
                add(menu, 9, "Archive chat…", "▣", inactive);
                add(menu, 10, "Delete chat…", "×", inactive);
            }
        });
        let id = selected as i32;
        match id {
            n if n == NEW as i32 => self.action(NEW, 0),
            n if n == REFRESH_CHAT as i32 => self.action(REFRESH_CHAT, 0),
            1 => self.toggle_pin(&self.selected.clone()),
            n if n == DIFF as i32 => self.action(DIFF, 0),
            2 => {
                set(self.title_edit, &text(self.heading));
                ShowWindow(self.heading, SW_HIDE);
                ShowWindow(self.title_edit, SW_SHOWNA);
                SetFocus(self.title_edit);
                SendMessageW(self.title_edit, EM_SETSEL, 0, -1);
            }
            3..=5 => {
                let value = match id {
                    3 => format!("codex://threads/{}", self.selected),
                    4 => self.workspace.clone(),
                    _ => self
                        .history
                        .messages
                        .iter()
                        .map(|(_, who, body)| format!("## {who}\n\n{body}"))
                        .collect::<Vec<_>>()
                        .join("\n\n"),
                };
                if !copy(self.w, &value) {
                    self.info("Clipboard unavailable.");
                }
            }
            6 => self.req(
                Pending::Fork,
                "thread/fork",
                json!({"threadId":self.selected,"cwd":self.workspace}),
            ),
            7 => {
                if let Err(e) = std::env::current_exe().and_then(|p| {
                    std::process::Command::new(p)
                        .arg("--thread")
                        .arg(&self.selected)
                        .spawn()
                }) {
                    self.info(&e.to_string())
                }
            }
            8 => self.desktop_actions(""),
            11 => vanilla_tasks::manage(self.w, &self.selected, &self.workspace),
            13 => schedule::edit(self),
            12 => self.req(
                Pending::Projects(Some(self.selected.clone())),
                "project/list",
                json!({"limit":200}),
            ),
            9 | 10 => {
                let (message, method) = if id == 9 {
                    ("Archive this chat?", "thread/archive")
                } else {
                    (
                        "Permanently delete this chat and its history?",
                        "thread/delete",
                    )
                };
                if form::message(
                    self.w,
                    message,
                    &text(self.heading),
                    MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
                ) == IDYES
                {
                    self.req(
                        Pending::Remove(self.selected.clone()),
                        method,
                        json!({"threadId":self.selected}),
                    );
                }
            }
            _ => {}
        }
    }
}
