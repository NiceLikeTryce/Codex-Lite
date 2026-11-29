use super::*;
use std::rc::Rc;

const PREVIOUS: i32 = 2900;
const NEXT: i32 = 2901;

struct Viewer {
    pictures: Vec<(String, Rc<images::Generated>)>,
    selected: usize,
    preview: Option<Rc<images::Thumbnail>>,
}

impl Viewer {
    fn refresh(&mut self, window: H) {
        self.preview = self.pictures[self.selected].1.viewer();
        set(
            window,
            &format!(
                "Generated image {} of {}",
                self.selected + 1,
                self.pictures.len()
            ),
        );
        unsafe {
            EnableWindow(GetDlgItem(window, PREVIOUS), (self.selected > 0) as i32);
            EnableWindow(
                GetDlgItem(window, NEXT),
                (self.selected + 1 < self.pictures.len()) as i32,
            );
            InvalidateRect(window, std::ptr::null(), 0);
        }
    }
}

pub fn open(owner: H, pictures: Vec<(String, Rc<images::Generated>)>, selected: usize) -> usize {
    let mut viewer = Viewer {
        pictures,
        selected,
        preview: None,
    };
    unsafe {
        DialogBoxIndirectParamW(
            GetModuleHandleW(std::ptr::null()),
            options::TEMPLATE.as_ptr().cast(),
            owner,
            Some(dialog),
            &mut viewer as *mut _ as isize,
        );
    }
    viewer.selected
}

unsafe extern "system" fn dialog(window: H, message: u32, w: usize, l: isize) -> isize {
    if message == WM_INITDIALOG {
        SetWindowLongPtrW(window, GWLP_USERDATA, l);
        let viewer = &mut *(l as *mut Viewer);
        let font = popup::install(window, "Generated image");
        let px = |value| popup::px(window, value);
        let work = popup::work_area(GetParent(window));
        let width = (work.right - work.left - 64).clamp(320, 1100);
        let height = (work.bottom - work.top - 64).clamp(260, 850);
        popup::place(window, work, work, width, height);
        let mut rect: RECT = zeroed();
        GetClientRect(window, &mut rect);
        let actions = [(PREVIOUS, "Previous"), (NEXT, "Next"), (IDCANCEL, "Close")];
        let actions = if viewer.pictures.len() <= 1 {
            &actions[2..]
        } else {
            &actions[..]
        };
        let gap = px(8);
        let button_width = px(120).min((rect.right - px(24) - gap * 2) / 3);
        let total = (button_width + gap) * actions.len() as i32 - gap;
        for (index, &(id, label)) in actions.iter().enumerate() {
            let button = control(
                window,
                "BUTTON",
                label,
                WS_TABSTOP | BS_OWNERDRAW as u32,
                id as usize,
                font,
            );
            appearance::install_hover(button);
            let x = (rect.right - total) / 2 + index as i32 * (button_width + gap);
            MoveWindow(button, x, rect.bottom - px(52), button_width, px(36), 1);
        }
        viewer.refresh(window);
        SetFocus(GetDlgItem(window, IDCANCEL));
        return 0;
    }
    let state = GetWindowLongPtrW(window, GWLP_USERDATA);
    if state == 0 {
        return 0;
    }
    let viewer = &mut *(state as *mut Viewer);
    match message {
        WM_SETTINGCHANGE | WM_THEMECHANGED => {
            appearance::refresh_popup(window);
            0
        }
        WM_CTLCOLORDLG | WM_CTLCOLORSTATIC => appearance::options_color(w as HDC),
        WM_PAINT => {
            let mut paint: PAINTSTRUCT = zeroed();
            let dc = BeginPaint(window, &mut paint);
            let mut client: RECT = zeroed();
            GetClientRect(window, &mut client);
            let mut image = RECT {
                left: 16,
                right: client.right - 16,
                top: popup::header(window) + 6,
                bottom: client.bottom - popup::px(window, 60),
            };
            FillRect(dc, &image, appearance::options_color(dc));
            if let Some(preview) = &viewer.preview {
                preview.draw(dc, image);
            } else {
                SetBkMode(dc, TRANSPARENT as i32);
                SetTextColor(dc, theme::color(appearance::INK));
                let font = SendDlgItemMessageW(window, IDCANCEL, WM_GETFONT, 0, 0);
                let previous = SelectObject(dc, font);
                DrawTextW(
                    dc,
                    wide("Image unavailable").as_ptr(),
                    -1,
                    &mut image,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );
                SelectObject(dc, previous);
            }
            EndPaint(window, &paint);
            1
        }
        WM_DRAWITEM if l != 0 => {
            appearance::settings_button(
                &*(l as *const DRAWITEMSTRUCT),
                None,
                appearance::SettingsButton::Action,
            );
            1
        }
        WM_COMMAND => {
            match (w & 65535) as i32 {
                PREVIOUS if viewer.selected > 0 => viewer.selected -= 1,
                NEXT if viewer.selected + 1 < viewer.pictures.len() => viewer.selected += 1,
                IDOK | IDCANCEL => {
                    EndDialog(window, 0);
                    return 1;
                }
                _ => return 0,
            }
            viewer.refresh(window);
            1
        }
        WM_CLOSE => {
            EndDialog(window, 0);
            1
        }
        _ => 0,
    }
}
