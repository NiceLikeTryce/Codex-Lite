use super::*;

const EDITOR_TEMPLATE: [u32; 6] = {
    let mut template = options::TEMPLATE;
    template[0] = (template[0] & !(DS_MODALFRAME as u32)) | WS_THICKFRAME | WS_MAXIMIZEBOX;
    template
};
const EDITOR_PATH: i32 = 2999;
const FIRST_INPUT: i32 = 3000;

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
    themed: bool,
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
        if f.themed {
            let dark = (!theme::is_light()) as i32;
            windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute(
                h,
                20,
                &dark as *const _ as _,
                4,
            );
        }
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
                let c = control(
                    h,
                    "COMBOBOX",
                    "",
                    WS_TABSTOP | CBS_DROPDOWNLIST as u32,
                    FIRST_INPUT as usize + i,
                    font,
                );
                for (n, val) in field.choices.iter().enumerate() {
                    SendMessageW(c, CB_ADDSTRING, 0, wide(val).as_ptr() as isize);
                    if *val == field.value {
                        SendMessageW(c, CB_SETCURSEL, n, 0);
                    }
                }
                c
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
            MoveWindow(
                input,
                17,
                y,
                462,
                if field.choices.is_empty() { size } else { 210 },
                1,
            );
            y += size + 10;
        }
        for (id, label, x) in [(IDOK, "OK", 382), (IDCANCEL, "Cancel", 282)] {
            let style = if f.themed {
                BS_OWNERDRAW as u32
            } else if id == IDOK {
                BS_DEFPUSHBUTTON as u32
            } else {
                0
            };
            let b = control(h, "BUTTON", label, WS_TABSTOP | style, id as usize, font);
            if f.themed {
                appearance::install_hover(b);
            }
            MoveWindow(b, x, y, 96, 31, 1);
        }
        let mut r: RECT = zeroed();
        GetWindowRect(GetParent(h), &mut r);
        SetWindowPos(h, 0, r.left + 45, r.top + 50, 510, y + 83, SWP_NOZORDER);
        if f.themed {
            SendMessageW(h, DM_SETDEFID, IDOK as usize, 0);
        }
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
        let form = GetWindowLongPtrW(h, GWLP_USERDATA) as *const Form;
        if !form.is_null() && (*form).themed {
            return appearance::options_color(w as isize);
        }
    }
    if m == WM_MEASUREITEM && l != 0 && chatmenu::measure(h, l) {
        return 1;
    }
    if m == WM_DRAWITEM {
        if l != 0 && chatmenu::draw(l) {
            return 1;
        }
        let form = GetWindowLongPtrW(h, GWLP_USERDATA) as *const Form;
        if !form.is_null() && (*form).themed {
            let item = &*(l as *const DRAWITEMSTRUCT);
            let kind = if item.CtlID == IDOK as u32 {
                appearance::SettingsButton::Primary
            } else {
                appearance::SettingsButton::Action
            };
            appearance::settings_button(item, None, kind);
            return 1;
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
    show_form(w, title, fields, false, 84, &options::TEMPLATE)
}
pub fn show_themed(w: H, title: &str, fields: Vec<Field>) -> Option<Vec<String>> {
    show_form(w, title, fields, true, 84, &options::TEMPLATE)
}
pub fn show_editor(w: H, title: &str, label: &str, value: &str) -> Option<String> {
    let mut field = Field::text(label, value);
    field.multiline = true;
    show_form(w, title, vec![field], true, 265, &EDITOR_TEMPLATE)?.pop()
}

pub fn confirm(owner: H, description: &str, action: &str) -> bool {
    confirm_with_title(owner, "Are you sure?", description, action)
}

pub fn confirm_with_title(owner: H, title: &str, description: &str, action: &str) -> bool {
    Confirmation {
        title,
        description,
        action,
        url: None,
    }
    .show(owner)
}

pub fn confirm_link(owner: H, url: &str) -> bool {
    Confirmation {
        title: "Open link",
        description: "Are you sure you want to open this link?",
        action: "Yes",
        url: Some(url),
    }
    .show(owner)
}

struct Confirmation<'a> {
    title: &'a str,
    description: &'a str,
    action: &'a str,
    url: Option<&'a str>,
}

impl Confirmation<'_> {
    fn show(&self, owner: H) -> bool {
        unsafe {
            DialogBoxIndirectParamW(
                GetModuleHandleW(std::ptr::null()),
                options::TEMPLATE.as_ptr().cast(),
                owner,
                Some(confirm_dialog),
                self as *const Self as isize,
            ) == IDYES as isize
        }
    }
}

unsafe extern "system" fn confirm_dialog(h: H, message: u32, w: usize, l: isize) -> isize {
    match message {
        WM_INITDIALOG => {
            let content = &*(l as *const Confirmation<'_>);
            set(h, content.title);
            let dark = (!theme::is_light()) as i32;
            windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute(
                h,
                20,
                &dark as *const _ as _,
                4,
            );
            let root = GetAncestor(h, GA_ROOTOWNER);
            let font = SendMessageW(GetDlgItem(root, STATUS as i32), WM_GETFONT, 0, 0);
            let font = if font == 0 {
                GetStockObject(DEFAULT_GUI_FONT)
            } else {
                font
            };
            let label = control(
                h,
                "STATIC",
                content.description,
                options::SS_NOPREFIX,
                0,
                font,
            );
            let (width, height, buttons_y, cancel) = if let Some(url) = content.url {
                MoveWindow(label, 22, 17, 466, 32, 1);
                let field = control(
                    h,
                    "EDIT",
                    url,
                    WS_TABSTOP | WS_VSCROLL | (ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL) as u32,
                    FIRST_INPUT as usize,
                    font,
                );
                MoveWindow(field, 22, 54, 458, 90, 1);
                (510, 239, 157, "No")
            } else {
                MoveWindow(label, 22, 21, 380, 55, 1);
                (430, 168, 84, "Cancel")
            };
            for (caption, id, x) in [
                (cancel, IDCANCEL, width - 230),
                (content.action, IDYES, width - 123),
            ] {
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
            let mut parent: RECT = zeroed();
            GetWindowRect(GetParent(h), &mut parent);
            let left = parent.left + ((parent.right - parent.left - width) / 2).max(0);
            let top = parent.top + ((parent.bottom - parent.top - height) / 2).max(0);
            SetWindowPos(h, 0, left, top, width, height, SWP_NOZORDER);
            SendMessageW(h, DM_SETDEFID, IDCANCEL as usize, 0);
            SetFocus(GetDlgItem(h, IDCANCEL));
            0
        }
        WM_CTLCOLORDLG | WM_CTLCOLORSTATIC => appearance::options_color(w as isize),
        WM_DRAWITEM if l != 0 => {
            let item = &*(l as *const DRAWITEMSTRUCT);
            let style = if item.CtlID == IDYES as u32 {
                appearance::SettingsButton::Primary
            } else {
                appearance::SettingsButton::Action
            };
            appearance::settings_button(item, None, style);
            1
        }
        WM_COMMAND => match (w & 65535) as i32 {
            id @ (IDYES | IDCANCEL) => {
                EndDialog(h, id as isize);
                1
            }
            _ => 0,
        },
        WM_CLOSE => {
            EndDialog(h, IDCANCEL as isize);
            1
        }
        _ => 0,
    }
}
fn show_form(
    w: H,
    title: &str,
    fields: Vec<Field>,
    themed: bool,
    multiline_height: i32,
    template: &[u32; 6],
) -> Option<Vec<String>> {
    let mut form = Form {
        title,
        fields,
        result: None,
        themed,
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
                && GetWindowLongPtrW(field, GWL_STYLE) & ES_READONLY as isize != 0;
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
        themed: true,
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
            themed: true,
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
