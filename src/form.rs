use super::*;

const EDITOR_TEMPLATE: [u32; 6] = {
    let mut template = options::TEMPLATE;
    template[0] = (template[0] & !(DS_MODALFRAME as u32)) | WS_THICKFRAME | WS_MAXIMIZEBOX;
    template
};
const EDITOR_PATH: i32 = 2999;
const FIRST_INPUT: i32 = 3000;
const SS_ICON: u32 = 0x0003;

pub struct Field<'a> {
    pub label: &'a str,
    pub value: String,
    pub choices: &'a [&'a str],
    pub multiline: bool,
}
impl<'a> Field<'a> {
    pub fn text(label: &'a str, value: &str) -> Self {
        Self {
            label,
            value: value.into(),
            choices: &[],
            multiline: false,
        }
    }
}
struct Form<'a> {
    title: &'a str,
    fields: Vec<Field<'a>>,
    result: Option<Vec<String>>,
    multiline_height: i32,
}

unsafe fn layout_editor(window: H) {
    let mut client: RECT = zeroed();
    GetClientRect(window, &mut client);
    let width = client.right - 34;
    let buttons_top = client.bottom - 47;
    for (id, x, y, width, height) in [
        (EDITOR_PATH, 17, 15, width, 22),
        (FIRST_INPUT, 17, 40, width, buttons_top - 50),
        (IDOK, client.right - 113, buttons_top, 96, 31),
        (IDCANCEL, client.right - 219, buttons_top, 96, 31),
    ] {
        MoveWindow(GetDlgItem(window, id), x, y, width, height, 1);
    }
}

unsafe extern "system" fn dialog(h: H, m: u32, w: usize, l: isize) -> isize {
    if matches!(m, WM_SETTINGCHANGE | WM_THEMECHANGED) {
        appearance::refresh_popup(h);
    }
    let editor = GetWindowLongPtrW(h, GWL_STYLE) & WS_THICKFRAME as isize != 0;
    if editor {
        if m == WM_GETMINMAXINFO {
            let limits = &mut *(l as *mut MINMAXINFO);
            limits.ptMinTrackSize = POINT { x: 440, y: 275 };
            return 1;
        }
        if m == WM_SIZE && w != SIZE_MINIMIZED as usize && GetDlgItem(h, FIRST_INPUT) != 0 {
            layout_editor(h);
            return 1;
        }
    }
    if m == WM_INITDIALOG {
        SetWindowLongPtrW(h, GWLP_USERDATA, l);
        let f = &*(l as *const Form);
        set(h, f.title);
        appearance::popup_chrome(h);
        let owner = GetAncestor(h, GA_ROOTOWNER);
        let font = SendMessageW(GetDlgItem(owner, STATUS as i32), WM_GETFONT, 0, 0);
        let font = if font == 0 {
            GetStockObject(DEFAULT_GUI_FONT)
        } else {
            font
        };
        let mut y = 15;
        for (i, field) in f.fields.iter().enumerate() {
            let label = if editor {
                control(
                    h,
                    "STATIC",
                    field.label,
                    options::SS_PATHELLIPSIS | options::SS_NOPREFIX,
                    EDITOR_PATH as usize,
                    font,
                )
            } else {
                control(h, "STATIC", field.label, 0, 0, font)
            };
            MoveWindow(label, 17, y, 465, 22, 1);
            y += 25;
            let input = if field.choices.is_empty() {
                control(
                    h,
                    "EDIT",
                    "",
                    WS_TABSTOP
                        | WS_BORDER
                        | if field.multiline {
                            WS_VSCROLL | (ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN) as u32
                        } else {
                            ES_AUTOHSCROLL as u32
                        },
                    FIRST_INPUT as usize + i,
                    font,
                )
            } else {
                let value = field
                    .choices
                    .iter()
                    .copied()
                    .find(|choice| *choice == field.value);
                let button = control(
                    h,
                    "BUTTON",
                    value.unwrap_or(""),
                    WS_TABSTOP | BS_OWNERDRAW as u32,
                    FIRST_INPUT as usize + i,
                    font,
                );
                appearance::install_hover(button);
                button
            };
            if field.choices.is_empty() {
                if field.multiline {
                    SendMessageW(input, EM_SETLIMITTEXT, 2 * 1024 * 1024, 0);
                    editor::install(input);
                    if editor {
                        spelling::install(input);
                    }
                }
                set(input, &field.value);
            }
            let size = if field.multiline {
                f.multiline_height
            } else {
                28
            };
            MoveWindow(input, 17, y, 462, size, 1);
            y += size + 10;
        }
        for (id, label, x) in [(IDOK, "OK", 382), (IDCANCEL, "Cancel", 282)] {
            let b = control(
                h,
                "BUTTON",
                label,
                WS_TABSTOP | BS_OWNERDRAW as u32,
                id as usize,
                font,
            );
            appearance::install_hover(b);
            MoveWindow(b, x, y, 96, 31, 1);
        }
        let mut r: RECT = zeroed();
        GetWindowRect(GetParent(h), &mut r);
        SetWindowPos(h, 0, r.left + 45, r.top + 50, 510, y + 83, SWP_NOZORDER);
        SendMessageW(h, DM_SETDEFID, IDOK as usize, 0);
        let input = GetDlgItem(h, FIRST_INPUT);
        SetFocus(input);
        if editor {
            SendMessageW(input, EM_SETSEL, 0, 0);
        }
        return 0;
    }
    if matches!(
        m,
        WM_CTLCOLORDLG | WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX
    ) {
        return appearance::options_color(w as isize);
    }
    if m == WM_MEASUREITEM && l != 0 && chatmenu::measure(h, l) {
        return 1;
    }
    if m == WM_DRAWITEM && l != 0 {
        if l != 0 && chatmenu::draw(l) {
            return 1;
        }
        let form = GetWindowLongPtrW(h, GWLP_USERDATA) as *const Form;
        if !form.is_null() {
            let item = &*(l as *const DRAWITEMSTRUCT);
            let kind = match item.CtlID as i32 {
                IDOK => appearance::SettingsButton::Primary,
                IDCANCEL => appearance::SettingsButton::Action,
                _ => appearance::SettingsButton::Dropdown,
            };
            appearance::settings_button(item, None, kind);
            return 1;
        }
    }
    if m == WM_COMMAND && (w >> 16) as u32 == BN_CLICKED {
        let id = (w & 65535) as i32;
        let form = GetWindowLongPtrW(h, GWLP_USERDATA) as *const Form;
        if id >= FIRST_INPUT {
            if let Some(field) = form
                .as_ref()
                .and_then(|form| form.fields.get((id - FIRST_INPUT) as usize))
                .filter(|field| !field.choices.is_empty())
            {
                choose(h, GetDlgItem(h, id), field.choices);
                return 1;
            }
        }
    }
    if m == WM_COMMAND && (w & 65535) == IDOK as usize {
        let f = &mut *(GetWindowLongPtrW(h, GWLP_USERDATA) as *mut Form);
        f.result = Some(
            (0..f.fields.len())
                .map(|i| text(GetDlgItem(h, FIRST_INPUT + i as i32)))
                .collect(),
        );
        EndDialog(h, 1);
        return 1;
    }
    if m == WM_CLOSE || (m == WM_COMMAND && (w & 65535) == IDCANCEL as usize) {
        EndDialog(h, 0);
        return 1;
    }
    0
}
pub fn show(w: H, title: &str, fields: Vec<Field>) -> Option<Vec<String>> {
    show_form(w, title, fields, 84, &options::TEMPLATE)
}
pub fn show_editor(w: H, title: &str, label: &str, value: &str) -> Option<String> {
    let mut field = Field::text(label, value);
    field.multiline = true;
    show_form(w, title, vec![field], 265, &EDITOR_TEMPLATE)?.pop()
}

pub unsafe fn choose(owner: H, button: H, choices: &[&str]) -> Option<usize> {
    let current = text(button);
    let font = SendMessageW(button, WM_GETFONT, 0, 0);
    let choice = chatmenu::themed_popup(owner, button, font, 0, |menu| {
        for (index, label) in choices.iter().enumerate() {
            let check = if *label == current { "✓" } else { "" };
            chatmenu::add_row(menu, index + 1, label, check, false, 0);
        }
    })
    .checked_sub(1)?;
    set(button, choices.get(choice)?);
    Some(choice)
}

pub fn confirm(owner: H, description: &str, action: &str) -> bool {
    confirm_with_title(owner, "Are you sure?", description, action)
}

pub fn confirm_with_title(owner: H, title: &str, description: &str, action: &str) -> bool {
    Confirmation {
        title,
        description,
        action,
        dismiss: Some("Cancel"),
        icon: 0,
        url: None,
    }
    .show(owner)
        == IDYES
}

pub fn confirm_link(owner: H, url: &str) -> bool {
    Confirmation {
        title: "Open link",
        description: "Are you sure you want to open this link?",
        action: "Yes",
        dismiss: Some("No"),
        icon: 0,
        url: Some(url),
    }
    .show(owner)
        == IDYES
}

pub fn message(owner: H, description: &str, title: &str, flags: u32) -> i32 {
    let confirm = flags & 0xf == MB_YESNO;
    Confirmation {
        title,
        description,
        action: if confirm { "Yes" } else { "OK" },
        dismiss: confirm.then_some("No"),
        icon: flags & 0xf0,
        url: None,
    }
    .show(owner)
}

struct Confirmation<'a> {
    title: &'a str,
    description: &'a str,
    action: &'a str,
    dismiss: Option<&'a str>,
    icon: u32,
    url: Option<&'a str>,
}

impl Confirmation<'_> {
    fn show(&self, owner: H) -> i32 {
        unsafe {
            DialogBoxIndirectParamW(
                GetModuleHandleW(std::ptr::null()),
                options::TEMPLATE.as_ptr().cast(),
                owner,
                Some(confirm_dialog),
                self as *const Self as isize,
            ) as i32
        }
    }
}

unsafe fn confirmation_text(
    dialog: H,
    text: &str,
    font: isize,
    left: i32,
    top: i32,
    width: i32,
    max_height: i32,
) -> i32 {
    let field = control(
        dialog,
        "EDIT",
        text,
        WS_TABSTOP | (ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL) as u32,
        FIRST_INPUT as usize,
        font,
    );
    MoveWindow(field, left, top, width, 38, 0);
    let dc = GetDC(field);
    let mut metrics: TEXTMETRICW = zeroed();
    let previous = SelectObject(dc, font);
    GetTextMetricsW(dc, &mut metrics);
    SelectObject(dc, previous);
    ReleaseDC(field, dc);
    let lines = SendMessageW(field, EM_GETLINECOUNT, 0, 0).max(1) as i32;
    let line_height = metrics.tmHeight.max(16) + metrics.tmExternalLeading;
    let height = (lines.saturating_mul(line_height) + 8).clamp(38, max_height.max(38));
    MoveWindow(field, left, top, width, height, 1);
    windows_sys::Win32::UI::Shell::SetWindowSubclass(field, Some(confirmation_wheel), 146, 0);
    height
}

unsafe extern "system" fn confirmation_wheel(
    field: H,
    message: u32,
    w: usize,
    l: isize,
    id: usize,
    remainder: usize,
) -> isize {
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
    if message == WM_MOUSEWHEEL {
        let delta = (w >> 16) as i16 as isize + remainder as isize;
        let lines = -(delta / 120) * 3;
        if lines != 0 {
            SendMessageW(field, EM_LINESCROLL, 0, lines);
        }
        SetWindowSubclass(field, Some(confirmation_wheel), id, (delta % 120) as usize);
        return 0;
    }
    if message == WM_NCDESTROY {
        RemoveWindowSubclass(field, Some(confirmation_wheel), id);
    }
    DefSubclassProc(field, message, w, l)
}

unsafe extern "system" fn confirm_dialog(h: H, message: u32, w: usize, l: isize) -> isize {
    match message {
        WM_INITDIALOG => {
            let content = &*(l as *const Confirmation<'_>);
            set(h, content.title);
            appearance::popup_chrome(h);
            let root = GetAncestor(h, GA_ROOTOWNER);
            let font = SendMessageW(GetDlgItem(root, STATUS as i32), WM_GETFONT, 0, 0);
            let font = if font == 0 {
                GetStockObject(DEFAULT_GUI_FONT)
            } else {
                font
            };
            let width = if content.url.is_some() { 510 } else { 480 };
            let owner = GetParent(h);
            let mut monitor: MONITORINFO = zeroed();
            monitor.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            let display = MonitorFromWindow(owner, MONITOR_DEFAULTTOPRIMARY);
            let area = if GetMonitorInfoW(display, &mut monitor) != 0 {
                monitor.rcWork
            } else {
                RECT {
                    right: GetSystemMetrics(SM_CXSCREEN),
                    bottom: GetSystemMetrics(SM_CYSCREEN),
                    ..zeroed()
                }
            };
            let mut parent = area;
            if owner != 0 {
                GetWindowRect(owner, &mut parent);
            }
            let work_height = area.bottom - area.top;
            let buttons_y = if let Some(url) = content.url {
                let label = control(
                    h,
                    "STATIC",
                    content.description,
                    options::SS_NOPREFIX,
                    0,
                    font,
                );
                MoveWindow(label, 22, 17, 466, 32, 1);
                67 + confirmation_text(h, url, font, 22, 54, 458, work_height - 149)
            } else {
                let icon = match content.icon {
                    MB_ICONERROR => IDI_ERROR,
                    MB_ICONWARNING => IDI_WARNING,
                    MB_ICONINFORMATION => IDI_INFORMATION,
                    MB_ICONQUESTION => IDI_QUESTION,
                    _ => std::ptr::null(),
                };
                let left = if icon.is_null() {
                    22
                } else {
                    let picture = control(h, "STATIC", "", SS_ICON, 0, font);
                    SendMessageW(picture, STM_SETICON, LoadIconW(0, icon) as usize, 0);
                    MoveWindow(picture, 22, 20, 32, 32, 1);
                    67
                };
                let width = width - left - 29;
                let mut bounds = RECT {
                    right: width,
                    ..zeroed()
                };
                let dc = GetDC(h);
                let previous = SelectObject(dc, font);
                DrawTextW(
                    dc,
                    wide(content.description).as_ptr(),
                    -1,
                    &mut bounds,
                    DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX | DT_EDITCONTROL,
                );
                SelectObject(dc, previous);
                ReleaseDC(h, dc);
                let max_height = (work_height - 113).max(38);
                let height = if bounds.bottom + 8 > max_height || content.description.contains('\n')
                {
                    let text = content
                        .description
                        .replace("\r\n", "\n")
                        .replace('\n', "\r\n");
                    confirmation_text(h, &text, font, left, 19, width, max_height)
                } else {
                    let label = control(
                        h,
                        "STATIC",
                        content.description,
                        options::SS_NOPREFIX,
                        0,
                        font,
                    );
                    let height = (bounds.bottom + 8).clamp(38, max_height);
                    MoveWindow(label, left, 19, width, height, 1);
                    height
                };
                31 + height
            };
            let accept = if content.dismiss.is_some() {
                IDYES
            } else {
                IDOK
            };
            for (caption, id, x) in [
                (content.dismiss, IDCANCEL, width - 230),
                (Some(content.action), accept, width - 123),
            ] {
                let Some(caption) = caption else { continue };
                let button = control(
                    h,
                    "BUTTON",
                    caption,
                    WS_TABSTOP | BS_OWNERDRAW as u32,
                    id as usize,
                    font,
                );
                MoveWindow(button, x, buttons_y, 94, 33, 1);
                appearance::install_hover(button);
            }
            let height = buttons_y + 82;
            let left = (parent.left + (parent.right - parent.left - width) / 2)
                .clamp(area.left, (area.right - width).max(area.left));
            let top = (parent.top + (parent.bottom - parent.top - height) / 2)
                .clamp(area.top, (area.bottom - height).max(area.top));
            SetWindowPos(h, 0, left, top, width, height, SWP_NOZORDER);
            let default = if accept == IDYES { IDCANCEL } else { IDOK };
            SendMessageW(h, DM_SETDEFID, default as usize, 0);
            SetFocus(GetDlgItem(h, default));
            0
        }
        WM_SETTINGCHANGE | WM_THEMECHANGED => {
            appearance::refresh_popup(h);
            0
        }
        WM_CTLCOLORDLG | WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT => {
            appearance::options_color(w as isize)
        }
        WM_MOUSEWHEEL if GetDlgItem(h, FIRST_INPUT) != 0 => {
            let field = GetDlgItem(h, FIRST_INPUT);
            let mut bounds: RECT = zeroed();
            GetWindowRect(field, &mut bounds);
            let point = POINT {
                x: l as i16 as i32,
                y: (l >> 16) as i16 as i32,
            };
            if PtInRect(&bounds, point) != 0 {
                SendMessageW(field, message, w, l);
                return 1;
            }
            0
        }
        WM_MEASUREITEM if l != 0 && chatmenu::measure(h, l) => 1,
        WM_DRAWITEM if l != 0 => {
            if chatmenu::draw(l) {
                return 1;
            }
            let item = &*(l as *const DRAWITEMSTRUCT);
            let style = if matches!(item.CtlID as i32, IDYES | IDOK) {
                appearance::SettingsButton::Primary
            } else {
                appearance::SettingsButton::Action
            };
            appearance::settings_button(item, None, style);
            1
        }
        WM_COMMAND => match (w & 65535) as i32 {
            id @ (IDYES | IDOK | IDCANCEL) => {
                let id = if GetDlgItem(h, IDYES) == 0 {
                    IDOK
                } else if id == IDOK {
                    IDCANCEL
                } else {
                    id
                };
                EndDialog(h, id as isize);
                1
            }
            _ => 0,
        },
        WM_CLOSE => {
            EndDialog(
                h,
                if GetDlgItem(h, IDYES) == 0 {
                    IDOK
                } else {
                    IDCANCEL
                } as isize,
            );
            1
        }
        _ => 0,
    }
}
fn show_form(
    w: H,
    title: &str,
    fields: Vec<Field>,
    multiline_height: i32,
    template: &[u32; 6],
) -> Option<Vec<String>> {
    let mut form = Form {
        title,
        fields,
        result: None,
        multiline_height,
    };
    unsafe {
        DialogBoxIndirectParamW(
            GetModuleHandleW(std::ptr::null()),
            template.as_ptr().cast(),
            w,
            Some(dialog),
            &mut form as *mut _ as isize,
        );
    }
    form.result
}

#[cfg(test)]
#[test]
fn confirmation_uses_current_palette_and_defaults_to_no() {
    thread_local! {
        static PROBE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    unsafe extern "system" fn check(_: H, _: u32, timer: usize, _: u32) {
        KillTimer(0, timer);
        let window = windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow();
        let dc = GetDC(window);
        let colors = || {
            SendMessageW(window, WM_CTLCOLORDLG, dc as usize, 0);
            (GetBkColor(dc), GetTextColor(dc))
        };
        let before = colors();
        let mut next = theme::current();
        next.apply_preset(theme::LIGHT_PRESET);
        let changed = next.commit().is_ok();
        SendMessageW(window, WM_THEMECHANGED, 0, 0);
        let after = colors();
        ReleaseDC(window, dc);
        PROBE.set(
            changed
                && before != after
                && after
                    == (
                        theme::color(appearance::COMPOSER),
                        theme::color(appearance::INK),
                    )
                && GetFocus() == GetDlgItem(window, IDCANCEL)
                && text(GetDlgItem(window, IDCANCEL)) == "No"
                && text(GetDlgItem(window, IDYES)) == "Yes",
        );
        SendMessageW(window, WM_CLOSE, 0, 0);
    }
    let mut dark = theme::current();
    dark.apply_preset(0);
    dark.commit().unwrap();
    assert_ne!(unsafe { SetTimer(0, 0, 80, Some(check)) }, 0);
    assert_ne!(
        message(
            0,
            "Keep protected data?",
            "Confirmation",
            MB_YESNO | MB_DEFBUTTON2
        ),
        IDYES
    );
    assert!(PROBE.get());
}

#[cfg(test)]
#[test]
fn link_confirmation_preserves_the_destination_and_requires_yes() {
    thread_local! {
        static PROBE: RefCell<(i32, String, bool)> = RefCell::new((0, String::new(), false));
    }
    unsafe extern "system" fn answer(_: H, _: u32, timer: usize, _: u32) {
        KillTimer(0, timer);
        let window = windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow();
        let field = GetDlgItem(window, FIRST_INPUT);
        let no = GetDlgItem(window, IDCANCEL);
        let yes = GetDlgItem(window, IDYES);
        let btn = PROBE.with(|probe| {
            let mut probe = probe.borrow_mut();
            probe.2 = text(window) == "Open link"
                && text(field) == probe.1
                && text(no) == "No"
                && text(yes) == "Yes"
                && GetFocus() == no
                && GetWindowLongPtrW(field, GWL_STYLE) & ES_READONLY as isize != 0
                && GetWindowLongPtrW(field, GWL_STYLE)
                    & (WS_BORDER | WS_VSCROLL | WS_HSCROLL) as isize
                    == 0
                && GetWindowLongPtrW(field, GWL_EXSTYLE)
                    & (WS_EX_CLIENTEDGE | WS_EX_STATICEDGE | WS_EX_WINDOWEDGE) as isize
                    == 0;
            probe.0
        });
        if btn == 0 {
            SendMessageW(window, WM_CLOSE, 0, 0);
        } else {
            SendMessageW(GetDlgItem(window, btn), BM_CLICK, 0, 0);
        }
    }
    let url = format!(
        "https://example.org/search?q={}&lang=en%2DUS#É",
        "word".repeat(300)
    );
    for answer_id in [IDCANCEL, IDYES, 0] {
        PROBE.with(|p| p.replace((answer_id, url.clone(), false)));
        assert_ne!(unsafe { SetTimer(0, 0, 80, Some(answer)) }, 0);
        assert_eq!(confirm_link(0, &url), answer_id == IDYES);
        assert!(PROBE.with(|p| p.borrow().2));
    }
}

#[cfg(test)]
#[test]
fn long_confirmation_scrolls_without_a_frame_or_scrollbars() {
    thread_local! {
        static PROBE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    unsafe extern "system" fn inspect(_: H, _: u32, timer: usize, _: u32) {
        KillTimer(0, timer);
        let window = windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow();
        let field = GetDlgItem(window, FIRST_INPUT);
        let before = SendMessageW(field, EM_GETFIRSTVISIBLELINE, 0, 0);
        SendMessageW(field, WM_MOUSEWHEEL, usize::from((-120i16) as u16) << 16, 0);
        let after = SendMessageW(field, EM_GETFIRSTVISIBLELINE, 0, 0);
        PROBE.set(
            field != 0
                && GetWindowLongPtrW(field, GWL_STYLE)
                    & (WS_BORDER | WS_VSCROLL | WS_HSCROLL) as isize
                    == 0
                && GetWindowLongPtrW(field, GWL_EXSTYLE)
                    & (WS_EX_CLIENTEDGE | WS_EX_STATICEDGE | WS_EX_WINDOWEDGE) as isize
                    == 0
                && SendMessageW(field, EM_GETLINECOUNT, 0, 0) >= 240
                && after > before
                && GetFocus() == GetDlgItem(window, IDCANCEL),
        );
        SendMessageW(window, WM_CLOSE, 0, 0);
    }
    assert_ne!(unsafe { SetTimer(0, 0, 80, Some(inspect)) }, 0);
    assert!(!confirm(
        0,
        &"Read this confirmation line.\n".repeat(240),
        "Continue"
    ));
    assert!(PROBE.get());
}

#[cfg(test)]
#[test]
fn global_instructions_editor_opens_without_selecting_text() {
    const CHECK_SELECTION: u32 = WM_APP + 1;
    unsafe extern "system" fn check_on_open(h: H, m: u32, w: usize, l: isize) -> isize {
        if m == CHECK_SELECTION {
            let input = GetDlgItem(h, FIRST_INPUT);
            let starts_at_caret = GetFocus() == input && SendMessageW(input, EM_GETSEL, 0, 0) == 0;
            EndDialog(h, starts_at_caret as isize);
            return 1;
        }
        let result = dialog(h, m, w, l);
        if m == WM_INITDIALOG {
            PostMessageW(h, CHECK_SELECTION, 0, 0);
        }
        result
    }

    let mut field = Field::text("Instructions", "a draft to keep");
    field.multiline = true;
    let mut form = Form {
        title: "Global AGENTS.md",
        fields: vec![field],
        result: None,
        multiline_height: 265,
    };
    let result = unsafe {
        DialogBoxIndirectParamW(
            GetModuleHandleW(std::ptr::null()),
            EDITOR_TEMPLATE.as_ptr().cast(),
            0,
            Some(check_on_open),
            &mut form as *mut Form as isize,
        )
    };
    assert_eq!(result, 1);
}

#[cfg(test)]
#[test]
fn editor_resize_expands_text_and_keeps_buttons_visible() {
    unsafe {
        let mut field = Field::text(r"C:\CodexLite\draft.md", "a draft to keep");
        field.multiline = true;
        let mut form = Form {
            title: "Global AGENTS.md",
            fields: vec![field],
            result: None,
            multiline_height: 265,
        };
        let editor = CreateDialogIndirectParamW(
            GetModuleHandleW(std::ptr::null()),
            EDITOR_TEMPLATE.as_ptr().cast(),
            0,
            Some(dialog),
            &mut form as *mut Form as isize,
        );
        assert_ne!(editor, 0);
        let resize_style = (WS_THICKFRAME | WS_MAXIMIZEBOX) as isize;
        assert_eq!(
            GetWindowLongPtrW(editor, GWL_STYLE) & resize_style,
            resize_style
        );
        let bounds = |id| {
            let mut rect: RECT = zeroed();
            GetWindowRect(GetDlgItem(editor, id), &mut rect);
            MapWindowPoints(0, editor, (&mut rect as *mut RECT).cast(), 2);
            rect
        };
        let initial = bounds(FIRST_INPUT);
        SetWindowPos(editor, 0, 0, 0, 850, 600, SWP_NOMOVE | SWP_NOZORDER);
        let expanded = bounds(FIRST_INPUT);
        assert!(expanded.right > initial.right && expanded.bottom > initial.bottom);
        let ok = bounds(IDOK);
        let cancel = bounds(IDCANCEL);
        assert!(ok.top > expanded.bottom && cancel.right < ok.left);
        assert_eq!(ok.right, expanded.right);
        let edit = GetDlgItem(editor, FIRST_INPUT);
        assert_eq!(text(edit), "a draft to keep");
        let mut key = MSG {
            hwnd: edit,
            message: WM_CHAR,
            wParam: 1, // Translated Ctrl+A from the modal dialog loop.
            ..zeroed()
        };
        if IsDialogMessageW(editor, &mut key) == 0 {
            DispatchMessageW(&key);
        }
        let mut selected = [0u32; 2];
        SendMessageW(
            edit,
            EM_GETSEL,
            selected.as_mut_ptr() as usize,
            selected.as_mut_ptr().add(1) as isize,
        );
        assert_eq!(selected, [0, 15]);
        DestroyWindow(editor);
    }
}
