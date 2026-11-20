use super::*;
use windows_sys::Win32::{
    System::{DataExchange::*, Memory::*},
    UI::{
        Input::KeyboardAndMouse::{VK_DOWN, VK_INSERT, VK_UP},
        Shell::{DefSubclassProc, SetWindowSubclass},
    },
};

pub unsafe fn install(edit: H) {
    SetWindowSubclass(edit, Some(edit_proc), 146, 0);
}

unsafe fn clipboard_text(edit: H) -> Option<Vec<u16>> {
    if OpenClipboard(edit) == 0 {
        return None;
    }
    let memory = GetClipboardData(13) as *mut std::ffi::c_void; // CF_UNICODETEXT
    let mut value = None;
    if !memory.is_null() {
        let bits = GlobalLock(memory).cast::<u16>();
        if !bits.is_null() {
            let units = std::slice::from_raw_parts(bits, GlobalSize(memory) / 2);
            value = units
                .iter()
                .position(|&ch| ch == 0)
                .map(|end| units[..end].to_vec());
            GlobalUnlock(memory);
        }
    }
    CloseClipboard();
    value
}

unsafe fn replace_text(edit: H, units: &[u16]) {
    let mut input = Vec::with_capacity(units.len() + 1);
    let mut units = units.iter().copied().peekable();
    while let Some(unit) = units.next() {
        if unit == 13 || unit == 10 {
            if unit == 13 && units.peek() == Some(&10) {
                units.next();
            }
            input.extend([13, 10]);
        } else {
            input.push(unit);
        }
    }
    input.push(0);
    SendMessageW(edit, EM_REPLACESEL, 1, input.as_ptr() as isize);
}

unsafe fn move_past_boundary(edit: H, toward_end: bool, extend: bool) -> bool {
    let mut first = 0u32;
    let mut last = 0u32;
    SendMessageW(
        edit,
        EM_GETSEL,
        &mut first as *mut _ as usize,
        &mut last as *mut _ as isize,
    );
    if first != last && !extend {
        return false;
    }
    let (anchor, active) = if first != last {
        let mut caret: POINT = zeroed();
        let position = SendMessageW(edit, EM_POSFROMCHAR, first as usize, 0);
        let at_first = position != -1
            && GetCaretPos(&mut caret) != 0
            && caret.x == position as i16 as i32
            && caret.y == (position >> 16) as i16 as i32;
        if at_first {
            (last, first)
        } else {
            (first, last)
        }
    } else {
        (first, last)
    };
    let line = SendMessageW(edit, EM_LINEFROMCHAR, active as usize, 0);
    let boundary = if toward_end {
        SendMessageW(edit, EM_GETLINECOUNT, 0, 0) - 1
    } else {
        0
    };
    if line != boundary {
        return false;
    }
    let end = if toward_end {
        GetWindowTextLengthW(edit)
    } else {
        0
    };
    let anchor = if extend {
        anchor as usize
    } else {
        end as usize
    };
    SendMessageW(edit, EM_SETSEL, anchor, end as isize);
    SendMessageW(edit, EM_SCROLLCARET, 0, 0);
    true
}

unsafe extern "system" fn edit_proc(
    edit: H,
    message: u32,
    key: usize,
    data: isize,
    _: usize,
    _: usize,
) -> isize {
    let shifted = || GetKeyState(VK_SHIFT as i32) < 0;
    if message == WM_PASTE
        || (message == WM_CHAR && key == 22)
        || (message == WM_KEYDOWN
            && key == VK_INSERT as usize
            && shifted()
            && GetKeyState(VK_CONTROL as i32) >= 0)
    {
        if GetDlgCtrlID(edit) as usize == INPUT_ID
            && GetWindowLongPtrW(edit, GWL_STYLE) & ES_READONLY as isize == 0
        {
            if let Some(image) = images::paste(edit) {
                SendMessageW(
                    GetParent(edit),
                    images::PASTE,
                    0,
                    &image as *const _ as isize,
                );
                return 0;
            }
        }
        if let Some(text) = clipboard_text(edit) {
            if !text.is_empty() {
                replace_text(edit, &text);
            }
            return 0;
        }
    }
    if message == WM_KEYDOWN
        && (key == VK_DOWN as usize || key == VK_UP as usize)
        && (shifted() || GetKeyState(VK_CONTROL as i32) >= 0)
        && GetKeyState(VK_MENU as i32) >= 0
        && move_past_boundary(edit, key == VK_DOWN as usize, shifted())
    {
        return 0;
    }
    DefSubclassProc(edit, message, key, data)
}

#[cfg(test)]
#[test]
fn native_edit_keeps_indents_line_breaks_and_unicode_and_moves_down_to_end() {
    unsafe {
        let edit = CreateWindowExW(
            0,
            wide("EDIT").as_ptr(),
            std::ptr::null(),
            WS_POPUP | ES_MULTILINE as u32,
            0,
            0,
            350,
            170,
            0,
            0,
            GetModuleHandleW(std::ptr::null()),
            std::ptr::null(),
        );
        assert_ne!(edit, 0);
        install(edit);
        let sample = "  first\n\tsecond\r\n\r\n  dernière — 🦀";
        replace_text(edit, &sample.encode_utf16().collect::<Vec<_>>());
        assert_eq!(text(edit), "  first\r\n\tsecond\r\n\r\n  dernière — 🦀");
        SendMessageW(edit, EM_SETSEL, 0, 0);
        assert!(!move_past_boundary(edit, true, false));
        SendMessageW(edit, EM_SETSEL, 4, 4);
        SendMessageW(edit, WM_KEYDOWN, VK_UP as usize, 0);
        assert_eq!(SendMessageW(edit, EM_GETSEL, 0, 0), 0);
        let start = SendMessageW(edit, EM_LINEINDEX, 3, 0);
        SendMessageW(edit, EM_SETSEL, start as usize, start);
        SendMessageW(edit, WM_KEYDOWN, VK_DOWN as usize, 0);
        let end = GetWindowTextLengthW(edit);
        assert_eq!(SendMessageW(edit, EM_GETSEL, 0, 0), end as isize * 65537);
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyboardState, SetKeyboardState};
        let mut saved = [0u8; 256];
        assert_ne!(GetKeyboardState(saved.as_mut_ptr()), 0);
        for control in [false, true] {
            let mut keys = saved;
            keys[VK_SHIFT as usize] = 0x80;
            keys[VK_CONTROL as usize] = if control { 0x80 } else { 0 };
            keys[VK_MENU as usize] = 0;
            assert_ne!(SetKeyboardState(keys.as_ptr()), 0);
            SendMessageW(edit, EM_SETSEL, 4, 4);
            SendMessageW(edit, WM_KEYDOWN, VK_UP as usize, 0);
            let up = SendMessageW(edit, EM_GETSEL, 0, 0);
            SendMessageW(edit, EM_SETSEL, start as usize, start);
            SendMessageW(edit, WM_KEYDOWN, VK_DOWN as usize, 0);
            let down = SendMessageW(edit, EM_GETSEL, 0, 0);
            SetKeyboardState(saved.as_ptr());
            assert_eq!(up, 4 << 16);
            assert_eq!(down, start | ((end as isize) << 16));
        }
        DestroyWindow(edit);
    }
}

#[cfg(test)]
#[test]
fn typing_restores_fixed_composer_padding_after_native_layout_changes() {
    unsafe {
        let parent = CreateWindowExW(
            0,
            wide("STATIC").as_ptr(),
            std::ptr::null(),
            WS_POPUP,
            0,
            0,
            500,
            300,
            0,
            0,
            GetModuleHandleW(std::ptr::null()),
            std::ptr::null(),
        );
        assert_ne!(parent, 0);
        let edit = control(
            parent,
            "EDIT",
            "",
            WS_VSCROLL | ES_MULTILINE as u32,
            INPUT_ID,
            GetStockObject(DEFAULT_GUI_FONT),
        );
        assert_ne!(edit, 0);
        MoveWindow(edit, 0, 0, 340, 110, 0);
        appearance::install_composer_hint(edit);
        appearance::format_composer(edit);
        let mut rect: RECT = zeroed();
        SendMessageW(edit, EM_GETRECT, 0, &mut rect as *mut _ as isize);
        let padding = rect.left;
        assert!(padding > 8);
        rect.left = 8;
        SendMessageW(edit, EM_SETRECTNP, 0, &rect as *const _ as isize);
        SendMessageW(edit, WM_CHAR, b'x' as usize, 0);
        SendMessageW(edit, EM_GETRECT, 0, &mut rect as *mut _ as isize);
        assert_eq!(rect.left, padding);
        assert_eq!(text(edit), "x");
        DestroyWindow(parent);
    }
}
