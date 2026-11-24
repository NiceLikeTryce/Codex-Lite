use super::*;
use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};

const CTRL: u8 = 1;
const SHIFT: u8 = 2;
const ALT: u8 = 4;
const SELECT_ALL_SUBCLASS: usize = 1;
const CTRL_A_CHARACTER: usize = 1;

pub unsafe fn install_select_all(edit: H) {
    SetWindowSubclass(edit, Some(select_all_proc), SELECT_ALL_SUBCLASS, 0);
}

pub unsafe fn is_text_control(window: H) -> bool {
    let mut class = [0u16; 16];
    let length = GetClassNameW(window, class.as_mut_ptr(), class.len() as i32) as usize;
    let name = String::from_utf16_lossy(&class[..length]);
    name.eq_ignore_ascii_case("EDIT") || name.eq_ignore_ascii_case("RICHEDIT50W")
}

unsafe extern "system" fn select_all_proc(
    edit: H,
    message: u32,
    key: usize,
    data: isize,
    _: usize,
    _: usize,
) -> isize {
    // Modal dialogs dispatch this translated control character in their own loop.
    if message == WM_CHAR && key == CTRL_A_CHARACTER {
        SendMessageW(edit, EM_SETSEL, 0, -1);
        return 0;
    }
    if message == WM_CONTEXTMENU && GetDlgCtrlID(edit) as usize != OUTPUT_ID {
        chatmenu::edit_popup(edit, data);
        return 0;
    }
    DefSubclassProc(edit, message, key, data)
}

pub const COMMANDS: [(&str, usize); 5] = [
    ("New chat", NEW),
    ("Settings", OPTIONS),
    ("Search chats", SIDEBAR_SEARCH),
    ("Refresh chat", REFRESH_CHAT),
    ("Toggle file changes", DIFF),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Binding {
    key: u16,
    modifiers: u8,
}
type Slots = [Option<Binding>; COMMANDS.len()];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shortcuts(Slots);
impl Default for Shortcuts {
    fn default() -> Self {
        Self([
            Some(Binding {
                key: 0x4e,
                modifiers: CTRL,
            }),
            Some(Binding {
                key: 0xbc,
                modifiers: CTRL,
            }),
            Some(Binding {
                key: 0x46,
                modifiers: CTRL,
            }),
            Some(Binding {
                key: 0x52,
                modifiers: CTRL,
            }),
            Some(Binding {
                key: 0x44,
                modifiers: CTRL | SHIFT,
            }),
        ])
    }
}

impl Binding {
    fn parse(value: &str) -> Result<Option<Self>, &'static str> {
        if value.trim().is_empty() || value.trim() == "—" {
            return Ok(None);
        }
        let mut parts = value.split('+').map(str::trim).peekable();
        let mut modifiers = 0;
        let key = loop {
            let part = parts.next().ok_or("Enter a key, such as Ctrl+K or F8.")?;
            let upper = part.to_ascii_uppercase();
            if parts.peek().is_none() {
                let bytes = upper.as_bytes();
                break match bytes {
                    [key] if key.is_ascii_alphanumeric() => u16::from(*key),
                    [b','] => 0xbc,
                    _ => upper
                        .strip_prefix('F')
                        .and_then(|value| value.parse::<u16>().ok())
                        .filter(|key| (1..=12).contains(key))
                        .map(|key| 0x6f + key)
                        .ok_or("Use a letter, number, comma, or F1 to F12.")?,
                };
            }
            let flag = match upper.as_str() {
                "CTRL" | "CONTROL" => CTRL,
                "SHIFT" => SHIFT,
                "ALT" => ALT,
                _ => return Err("Use Ctrl, Shift, or Alt before the key."),
            };
            if modifiers & flag != 0 {
                return Err("A modifier can only appear once.");
            }
            modifiers |= flag;
        };
        if key < 0x70 && modifiers & (CTRL | ALT) == 0 {
            return Err("Letter and number shortcuts require Ctrl or Alt.");
        }
        if (modifiers == CTRL && matches!(key, 0x41 | 0x43 | 0x56 | 0x58 | 0x59 | 0x5a))
            || modifiers & ALT != 0 && key == 0x73
            || modifiers == CTRL | ALT
            || modifiers == CTRL | ALT | SHIFT
        {
            return Err("This shortcut is reserved by Windows or text editing.");
        }
        Ok(Some(Self { key, modifiers }))
    }

    fn display(self) -> String {
        let mut label = String::new();
        for (flag, caption) in [(CTRL, "Ctrl+"), (SHIFT, "Shift+"), (ALT, "Alt+")] {
            if self.modifiers & flag != 0 {
                label.push_str(caption);
            }
        }
        match self.key {
            0x70..=0x7b => label.push_str(&format!("F{}", self.key - 0x6f)),
            0xbc => label.push(','),
            key => label.push(char::from(key as u8)),
        }
        label
    }
}

impl Shortcuts {
    pub fn labels(&self) -> [String; COMMANDS.len()] {
        self.0
            .map(|slot| slot.map_or_else(String::new, Binding::display))
    }

    pub fn stored(&self, data: &Value) -> Self {
        let Some(list) = data.as_array().filter(|list| list.len() == COMMANDS.len()) else {
            return self.clone();
        };
        Self::parse(list.iter().map(|item| item.as_str().unwrap_or("")))
            .unwrap_or_else(|_| self.clone())
    }

    fn parse<'a>(values: impl IntoIterator<Item = &'a str>) -> Result<Self, String> {
        let mut bindings = [None; COMMANDS.len()];
        for (index, (value, (name, _))) in values.into_iter().zip(COMMANDS).enumerate() {
            let binding = Binding::parse(value).map_err(|message| format!("{name}: {message}"))?;
            if binding.is_some() && bindings[..index].contains(&binding) {
                return Err(format!("{name}: that shortcut is already assigned."));
            }
            bindings[index] = binding;
        }
        Ok(Self(bindings))
    }

    pub unsafe fn command(&self, msg: &MSG) -> Option<usize> {
        if !matches!(msg.message, WM_KEYDOWN | WM_SYSKEYDOWN) || msg.lParam & (1 << 30) != 0 {
            return None;
        }
        let modifiers = [(CTRL, VK_CONTROL), (SHIFT, VK_SHIFT), (ALT, VK_MENU)]
            .into_iter()
            .fold(0, |value, (flag, key)| {
                value | if GetKeyState(key as i32) < 0 { flag } else { 0 }
            });
        let binding = Binding {
            key: msg.wParam as u16,
            modifiers,
        };
        self.0
            .iter()
            .position(|slot| *slot == Some(binding))
            .map(|index| COMMANDS[index].1)
    }
}

pub unsafe fn edit(owner: H, shortcuts: &mut Shortcuts) {
    let mut values = shortcuts.labels().to_vec();
    loop {
        let fields = COMMANDS
            .iter()
            .zip(&values)
            .map(|((label, _), value)| form::Field::text(label, value))
            .collect();
        let Some(entered) = form::show(owner, "Keyboard shortcuts", fields) else {
            return;
        };
        match Shortcuts::parse(entered.iter().map(String::as_str)) {
            Ok(updated) => {
                *shortcuts = updated;
                return;
            }
            Err(error) => {
                form::message(owner, &error, "Keyboard shortcuts", MB_OK | MB_ICONWARNING);
                values = entered;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_defaults_and_rejects_duplicate_or_reserved_shortcuts() {
        let defaults = Shortcuts::default();
        assert_eq!(defaults.stored(&json!(defaults.labels())), defaults);
        assert!(Shortcuts::parse(["Ctrl+K", "ctrl+k"]).is_err());
        assert!(Binding::parse("Ctrl+V").is_err());
        assert_eq!(
            Binding::parse("Shift+F8").unwrap().unwrap().display(),
            "Shift+F8"
        );
        assert_eq!(Binding::parse("").unwrap(), None);
    }

    #[test]
    fn ctrl_a_selects_complete_editable_and_read_only_text() {
        unsafe {
            use windows_sys::Win32::System::LibraryLoader::{
                LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
            };
            let module = LoadLibraryExW(
                wide("msftedit.dll").as_ptr(),
                0,
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            );
            assert_ne!(module, 0);
            let parent = CreateWindowExW(
                0,
                wide("STATIC").as_ptr(),
                std::ptr::null(),
                WS_POPUP,
                0,
                0,
                220,
                100,
                0,
                0,
                GetModuleHandleW(std::ptr::null()),
                std::ptr::null(),
            );
            assert_ne!(parent, 0);
            let value = "All text should be selected, including the part below the visible area. "
                .repeat(5);
            for (class, style) in [
                ("EDIT", 0),
                (
                    "RICHEDIT50W",
                    (ES_READONLY | ES_MULTILINE | ES_AUTOVSCROLL) as u32,
                ),
            ] {
                let edit = control(parent, class, &value, style, 1, 0);
                assert_ne!(edit, 0);
                assert!(is_text_control(edit));
                MoveWindow(edit, 0, 0, 120, 25, 0);
                SendMessageW(edit, WM_CHAR, CTRL_A_CHARACTER, 0);
                let mut first = 0u32;
                let mut last = 0u32;
                SendMessageW(
                    edit,
                    EM_GETSEL,
                    &mut first as *mut u32 as usize,
                    &mut last as *mut u32 as isize,
                );
                assert_eq!(first, 0, "{class}");
                let length = value.len() as u32;
                // Rich Edit can include its final paragraph marker in the selection.
                let limit = length + u32::from(class == "RICHEDIT50W");
                assert!((length..=limit).contains(&last), "{class}: {last}");
                DestroyWindow(edit);
            }
            DestroyWindow(parent);
            FreeLibrary(module);
        }
    }
}
