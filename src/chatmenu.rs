use super::*;
use appearance::MenuIcon;
use std::os::windows::process::CommandExt;
use windows_sys::Win32::System::{DataExchange::*, Memory::*};

const MENU_DATA: usize = 0x434d0000;
#[derive(Clone)]
struct MenuRow {
    label: String,
    label_font: HFONT,
    icon: MenuIcon,
    disabled: bool,
    divider: bool,
    submenu: bool,
}

struct MenuDrawing {
    rows: Vec<MenuRow>,
    font: HFONT,
    dpi: i32,
    min_width: u32,
    upward_submenu: Option<(HMENU, u32, HMENU)>,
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
        let old = SelectObject(
            dc,
            if row.label_font == 0 {
                font
            } else {
                row.label_font
            },
        );
        let label = wide(&row.label);
        GetTextExtentPoint32W(dc, label.as_ptr(), label.len() as i32 - 1, &mut size);
        SelectObject(dc, old);
        ReleaseDC(owner, dc);
    }
    item.itemWidth = ((size.cx + px(65)).max(px(185)) as u32).max(min_width);
    item.itemHeight = if row.divider { px(9) } else { px(31) } as u32;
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
        row.label_font,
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

pub unsafe fn add_upward_submenu(menu: HMENU, label: &str, glyph: &'static str, submenu: HMENU) {
    let index = GetMenuItemCount(menu) as u32;
    add_row(menu, 0, label, glyph, false, submenu);
    DRAWING.with(|drawing| {
        drawing.borrow_mut().as_mut().unwrap().upward_submenu = Some((menu, index, submenu));
    });
}

unsafe extern "system" fn find_submenu_window(code: i32, w: usize, l: isize) -> isize {
    if code == HC_ACTION as i32 {
        let message = &*(l as *const CWPSTRUCT);
        if message.message == WM_WINDOWPOSCHANGING {
            let submenu = DRAWING.with(|drawing| drawing.borrow().as_ref()?.upward_submenu);
            let mut info = MENUBARINFO {
                cbSize: std::mem::size_of::<MENUBARINFO>() as u32,
                ..zeroed()
            };
            if submenu.is_some_and(|(_, _, menu)| {
                GetMenuBarInfo(message.hwnd, OBJID_CLIENT, 0, &mut info) != 0 && info.hMenu == menu
            }) {
                // The thread hook identifies the window. Its subclass can edit the placement.
                windows_sys::Win32::UI::Shell::SetWindowSubclass(
                    message.hwnd, Some(position_submenu), 1, 0,
                );
            }
        }
    }
    CallNextHookEx(0, code, w, l)
}

unsafe extern "system" fn position_submenu(
    window: H,
    message: u32,
    w: usize,
    l: isize,
    id: usize,
    _: usize,
) -> isize {
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass};
    if message == WM_NCDESTROY {
        RemoveWindowSubclass(window, Some(position_submenu), id);
    } else if message == WM_WINDOWPOSCHANGING {
        let position = &mut *(l as *mut WINDOWPOS);
        if position.flags & (SWP_NOMOVE | SWP_SHOWWINDOW) == SWP_SHOWWINDOW {
            let menus = DRAWING.with(|drawing| drawing.borrow().as_ref()?.upward_submenu);
            if let Some((parent, index, _)) = menus {
                let mut row: RECT = zeroed();
                let mut menu: RECT = zeroed();
                if GetMenuItemRect(0, parent, index, &mut row) != 0 && GetWindowRect(window, &mut menu) != 0 {
                    let monitor = MonitorFromRect(&row, MONITOR_DEFAULTTONEAREST);
                    let mut bounds = MONITORINFO {
                        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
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
        }
    }
    DefSubclassProc(window, message, w, l)
}

#[cfg(test)]
#[test]
fn reasoning_submenu_uses_native_cascade_and_opens_upward() {
    use std::cell::Cell;

    thread_local! {
        static PROBE: Cell<(HMENU, HMENU, u32)> = const { Cell::new((0, 0, 0)) };
        static RESULT: Cell<Option<(RECT, RECT)>> = const { Cell::new(None) };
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
                RESULT.set(Some((row, first)));
                PostThreadMessageW(
                    GetWindowThreadProcessId(owner, std::ptr::null_mut()), WM_KEYDOWN, 0x0d, 0,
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
            0, wide("STATIC").as_ptr(), std::ptr::null(), WS_POPUP,
            0, 0, 32, 32, 0, 0, 0, std::ptr::null(),
        );
        assert_ne!(owner, 0);
        let x = GetSystemMetrics(SM_CXSCREEN) / 2;
        let y = GetSystemMetrics(SM_CYSCREEN) / 2;
        let id = popup_at(
            owner,
            POINT { x, y },
            GetStockObject(DEFAULT_GUI_FONT),
            TPM_BOTTOMALIGN | TPM_NOANIMATION,
            0,
            |menu| {
                let submenu = CreatePopupMenu();
                for (id, name) in [(1, "High"), (2, "Medium"), (3, "Low")] {
                    add_row(submenu, id, name, "", false, 0);
                }
                add_upward_submenu(menu, "Reasoning effort", "", submenu);
                add_row(menu, 4, "Model", "", false, 0);
                PROBE.set((menu, submenu, 0));
                assert_ne!(SetTimer(owner, 1, 40, Some(poll)), 0);
            },
        );
        KillTimer(owner, 1);
        DestroyWindow(owner);
        let (row, submenu) = RESULT.get().expect("keyboard navigation opened the submenu");
        assert!(submenu.top < row.top, "submenu top {} should start above the parent row {}", submenu.top, row.top);
        assert!((submenu.bottom - row.bottom).abs() <= 8, "submenu bottom should align with the parent row");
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
    insert_row(menu, id, label, icon, disabled, submenu, 0);
}

pub unsafe fn add_font_row(menu: HMENU, id: usize, label: &str, glyph: &'static str, font: HFONT) {
    insert_row(menu, id, label, MenuIcon::Glyph(glyph), false, 0, font);
}

unsafe fn insert_row(
    menu: HMENU,
    id: usize,
    label: &str,
    icon: MenuIcon,
    disabled: bool,
    submenu: HMENU,
    label_font: HFONT,
) {
    let row = MenuRow {
        label: label.to_owned(),
        label_font,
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
    InsertMenuItemW(menu, GetMenuItemCount(menu) as u32, 1, &info);
}

pub unsafe fn themed_popup(
    owner: H,
    anchor: H,
    font: HFONT,
    flags: u32,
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
    popup_at(owner, POINT { x, y }, font, flags, 0, populate)
}

pub unsafe fn popup_at(
    owner: H,
    point: POINT,
    font: HFONT,
    flags: u32,
    min_width: u32,
    populate: impl FnOnce(HMENU),
) -> usize {
    let menu = CreatePopupMenu();
    if menu == 0 {
        return 0;
    }
    let dpi = windows_sys::Win32::UI::HiDpi::GetDpiForWindow(owner).max(96) as i32;
    let previous = DRAWING.replace(Some(MenuDrawing {
        rows: Vec::new(),
        font,
        dpi,
        min_width,
        upward_submenu: None,
    }));
    populate(menu);
    let upward = DRAWING.with(|state| state.borrow().as_ref().unwrap().upward_submenu.is_some());
    let hook = if upward {
        SetWindowsHookExW(
            WH_CALLWNDPROC,
            Some(find_submenu_window),
            0,
            GetWindowThreadProcessId(owner, std::ptr::null_mut()),
        )
    } else {
        0
    };
    let background = CreateSolidBrush(theme::color(appearance::SURFACE));
    let mut style: MENUINFO = zeroed();
    style.cbSize = std::mem::size_of::<MENUINFO>() as u32;
    style.fMask = MIM_BACKGROUND | MIM_APPLYTOSUBMENUS;
    style.hbrBack = background;
    SetMenuInfo(menu, &style);
    let result = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_RIGHTBUTTON | flags,
        point.x,
        point.y,
        0,
        owner,
        std::ptr::null(),
    );
    if hook != 0 {
        UnhookWindowsHookEx(hook);
    }
    DestroyMenu(menu);
    DeleteObject(background);
    DRAWING.replace(previous);
    result as usize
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
    let font = SendMessageW(edit, WM_GETFONT, 0, 0);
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
    let command = popup_at(GetParent(edit), point, font, 0, 0, |menu| {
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
fn font_menu_previews_are_measured_in_their_own_font() {
    unsafe {
        let base = app_font("Arial", 18, 400);
        let preview = app_font("Courier New", 18, 400);
        let menu = CreatePopupMenu();
        let previous = DRAWING.replace(Some(MenuDrawing {
            rows: Vec::new(),
            font: base,
            dpi: 96,
            min_width: 0,
            upward_submenu: None,
        }));
        let sample = "WWWWWWWWWWWWWWWWWWWW";
        add_row(menu, 1, sample, "", false, 0);
        add_font_row(menu, 2, sample, "✓", preview);
        let width = |index| {
            let mut measurement = MEASUREITEMSTRUCT {
                CtlType: ODT_MENU,
                itemData: MENU_DATA + index,
                ..zeroed()
            };
            assert!(measure(0, (&mut measurement as *mut _) as isize));
            measurement.itemWidth
        };
        assert!(width(0) > width(1));
        DestroyMenu(menu);
        DRAWING.replace(previous);
        DeleteObject(preview);
        DeleteObject(base);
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
        let selected = themed_popup(self.w, self.heading, self.font, 0, |menu| {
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
