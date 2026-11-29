use super::*;
use crate::theme::Settings;
use windows_sys::Win32::UI::Controls::Dialogs::*;
// Static control styles from winuser.h.
const SS_CENTER: u32 = 0x0001;
const SS_OWNERDRAW: u32 = 0x000d;
pub(crate) const SS_NOPREFIX: u32 = 0x0080;
const SS_CENTERIMAGE: u32 = 0x0200;
pub(crate) const SS_PATHELLIPSIS: u32 = 0x8000;
const HEADING_FONT_PROPERTY: &str = "CodexLiteSettingsHeadingFont";
const TITLE_FONT_PROPERTY: &str = "CodexLiteSettingsTitleFont";
const TAB_FONT_PROPERTY: &str = "CodexLiteSettingsTabFont";
const CHOICES_PROPERTY: &str = "CodexLiteSettingsChoices";
const SECTION_PROPERTY: &str = "CodexLiteSettingsSection";
const LAST_APPLIED: &str = "CodexLiteLastApplied";
const SHOW_SAVED: &str = "CodexLiteApplySaved";
const SCALE_PROPERTY: &str = "CodexLiteSettingsScale";
const FONT_PROPERTY: &str = "CodexLiteOptionsFont";
const GENERAL: i32 = 2244;
const APPEARANCE: i32 = 2245;
const ACCOUNT: i32 = 2247;
const WORKFLOW: i32 = 2248;
const CONNECTIONS: i32 = 2266;
const ANTIGRAVITY: i32 = 2341;
const ANTIGRAVITY_SIGN_IN: i32 = 2342;
const DEFAULT_HARNESS: i32 = 2343;
const ANTIGRAVITY_GET_CODE: i32 = 2344;
const ANTIGRAVITY_ENTER_CODE: i32 = 2345;
const ANTIGRAVITY_STATUS: i32 = 2346;
const ANTIGRAVITY_USAGE: i32 = 2347;
const GOOGLE_AI_CREDITS: i32 = 2348;
const ANTIGRAVITY_QUOTA_HELP: i32 = 2352;
const ANTIGRAVITY_OPEN_USAGE: i32 = 2349;
const ANTIGRAVITY_TIMER: usize = 0x4147;
const ANTIGRAVITY_ACCOUNT: &str = "CodexLiteAntigravityAccount";

#[derive(Default)]
struct AntigravityAccount {
    install: Option<std::sync::mpsc::Receiver<std::io::Result<()>>>,
    login: Option<antigravity_account::Login>,
    url: Option<String>,
    sent_code: bool,
}

unsafe fn antigravity_state(h: H) -> *mut AntigravityAccount {
    GetPropW(h, wide(ANTIGRAVITY_ACCOUNT).as_ptr()) as *mut AntigravityAccount
}

unsafe fn poll_antigravity(h: H) {
    use std::sync::mpsc::TryRecvError;

    let Some(account) = antigravity_state(h).as_mut() else {
        return;
    };
    let mut launch = None;
    let mut message = None;
    if let Some(result) = account.install.as_ref().and_then(|rx| match rx.try_recv() {
        Ok(result) => Some(result),
        Err(TryRecvError::Disconnected) => Some(Err(std::io::Error::other("Installer stopped."))),
        Err(TryRecvError::Empty) => None,
    }) {
        account.install = None;
        if result.is_ok() {
            match antigravity_account::Login::start() {
                Ok(login) => {
                    account.login = Some(login);
                    message = Some("Opening Google sign-in…");
                }
                Err(_) => message = Some("CLI installed. Select Sign in with Google to retry."),
            }
        } else {
            message = Some("CLI installation failed. Check your connection and try again.");
        }
    }
    if let Some(login) = account.login.as_mut() {
        if let Some(url) = login.url() {
            account.url = Some(url.clone());
            launch = Some(url);
            message = Some("Finish signing in with Google, then select Enter code.");
        }
        if let Some(success) = login.finished() {
            launch = None;
            account.login = None;
            account.url = None;
            account.sent_code = false;
            if success {
                message = Some("Signed in to Antigravity.");
                PostMessageW(GetParent(h), account_setup::AGY_CONNECTED, 0, 0);
            } else {
                message = Some("Sign-in failed or expired. Select Get code to try again.");
            }
        }
    }
    let cli_available = antigravity::executable().is_ok();
    let pending = account.login.is_some() || account.install.is_some();
    let ready = account.url.is_some() && !account.sent_code;
    let label = if !cli_available {
        "Install Antigravity CLI and sign in"
    } else {
        "Sign in with Google"
    };
    let button = GetDlgItem(h, ANTIGRAVITY_SIGN_IN);
    if text(button) != label {
        set(button, label);
    }
    EnableWindow(button, i32::from(!pending));
    EnableWindow(
        GetDlgItem(h, ANTIGRAVITY_GET_CODE),
        (cli_available && !account.sent_code && account.install.is_none()) as i32,
    );
    EnableWindow(GetDlgItem(h, ANTIGRAVITY_ENTER_CODE), ready as i32);
    if !pending {
        KillTimer(h, ANTIGRAVITY_TIMER);
    }
    if let Some(label) = message {
        set(GetDlgItem(h, ANTIGRAVITY_STATUS), label);
    }
    if let Some(url) = launch {
        if let Err(error) = open_antigravity_url(h, &url) {
            set(GetDlgItem(h, ANTIGRAVITY_STATUS), &error.to_string());
        }
    }
}

unsafe fn open_antigravity_url(h: H, url: &str) -> std::io::Result<()> {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    let launched = ShellExecuteW(h, wide("open").as_ptr(), wide(url).as_ptr(),
        std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL);
    if launched <= 32 {
        return Err(std::io::Error::other("Could not open your browser."));
    }
    Ok(())
}

unsafe fn antigravity_command(h: H, id: i32) {
    let account = antigravity_state(h);
    let Some(state) = account.as_mut() else {
        return;
    };
    let result = match id {
        ANTIGRAVITY_SIGN_IN if antigravity::executable().is_err() => {
            if state.install.is_none() {
                let (send, receive) = std::sync::mpsc::channel();
                state.install = Some(receive);
                std::thread::spawn(move || {
                    let _ = send.send(account_setup::install(true));
                });
                set(GetDlgItem(h, ANTIGRAVITY_STATUS), "Installing Antigravity CLI…");
                EnableWindow(GetDlgItem(h, ANTIGRAVITY_SIGN_IN), 0);
                SetTimer(h, ANTIGRAVITY_TIMER, 150, None);
            }
            return;
        }
        ANTIGRAVITY_SIGN_IN | ANTIGRAVITY_GET_CODE => {
            if let Some(url) = state.url.clone() {
                if let Err(error) = open_antigravity_url(h, &url) {
                    set(GetDlgItem(h, ANTIGRAVITY_STATUS), &error.to_string());
                }
                return;
            }
            if state.login.is_some() {
                return;
            }
            antigravity_account::Login::start().map(|login| {
                state.login = Some(login);
                set(GetDlgItem(h, ANTIGRAVITY_STATUS), "Opening Google sign-in…");
            })
        }
        ANTIGRAVITY_ENTER_CODE => {
            let field = form::Field {
                password: true,
                ..form::Field::text("Google authorization code or callback URL", "")
            };
            // The modal dialog pumps the settings timer. Reacquire the pending login afterward.
            let Some(code) = form::show(h, "Enter Antigravity code", vec![field])
                .and_then(|mut values| values.pop()) else {
                    return;
                };
            let Some(state) = antigravity_state(h).as_mut() else {
                return;
            };
            if let Some(login) = state.login.as_mut() {
                login.submit(&code).map(|()| {
                    state.sent_code = true;
                    set(GetDlgItem(h, ANTIGRAVITY_STATUS), "Connecting to Antigravity…");
                })
            } else {
                Err(std::io::Error::other("The authorization request expired. Select Get code to retry."))
            }
        }
        _ => return,
    };
    match result {
        Ok(()) => {
            poll_antigravity(h);
            if let Some(account) = antigravity_state(h).as_ref() {
                if account.login.is_some() {
                    SetTimer(h, ANTIGRAVITY_TIMER, 150, None);
                }
            }
        }
        Err(error) => notify_error(h, "Antigravity", &error.to_string()),
    }
}
const PERSONALIZATION: i32 = 2280;
const USAGE_SECTION: i32 = 2290;
pub const SEARCH: i32 = 2297;
pub const SEARCH_RESULTS: i32 = 2298;
const SEARCH_GROUP: i32 = 2299;
const SEARCH_INDEX: &str = "CodexLiteSettingsSearch";
const FOLLOW_UP: i32 = 2282;
const INSTRUCTIONS: i32 = 2283;
const EDIT_SHORTCUTS: i32 = 2284;
const RESET_SHORTCUTS: i32 = 2285;
const IMPORT_THEME: i32 = 2286;
const EXPORT_THEME: i32 = 2287;
const INTERFACE: i32 = 2249;
const UI_SIZE: i32 = 2260;
const REDUCE_MOTION: i32 = 2261;
const PERMISSION_DEFAULT: i32 = 2262;
const PERMISSION_NOTIFICATIONS: i32 = 2263;
const NOTIFICATION_SOUND: i32 = 2264;
const CLOSE_TO_TRAY: i32 = 2267;
const KEEP_AWAKE: i32 = 2256;
const WORKSPACE_NOTE: i32 = 2265;
const DEFAULT_WORKSPACE: i32 = 2257;
const DATA_DIRECTORY: i32 = 2335;
const RESTART_BUTTON: i32 = 2336;
const CONTENT_FACE: i32 = 2337;
const UI_FACE: i32 = 2338;
const DIFF_MARKERS: i32 = 2258;
const CONTEXT_USAGE: i32 = 2259;
const GENERAL_MODEL: i32 = 2250;
const MODELS: i32 = 2325;
pub const MODEL_LIST: i32 = 2327;
const MODEL_COUNT: i32 = 2328;
const MODEL_COUNT_TOP: i32 = 158;
const MODEL_LIST_TOP: i32 = 187;
pub const EFFORT_LIST: i32 = 2339;
const EFFORT_HEADING: i32 = 2340;
const BACK_TOP: i32 = 108 + SECTIONS.len() as i32 * 31 + 3;
const MODEL_ACTIVATED: u32 = 0x4000;
const GENERAL_EFFORT: i32 = 2251;
const CONTENT_SIZE: i32 = 2252;
const CODE_SIZE: i32 = 2253;
const NOTIFICATIONS: i32 = 2254;
const NOTIFICATION_SECTION: i32 = 2320;
const POINTER_CURSORS: i32 = 2321;
const USAGE_AUTO: i32 = 2322;
const ACCOUNT_PROFILE: i32 = 2323;
const CODEX_SETUP: i32 = 2350;
const CODEX_SETUP_STATUS: i32 = 2351;
const ACCOUNT_USAGE: i32 = 2324;
pub const CLOSED: u32 = WM_APP + 31;
pub const APPLIED: u32 = WM_APP + 32;
pub const ACCOUNT_MANAGE: u32 = WM_APP + 34;
pub const SHOW_ACCOUNT_ANALYTICS: u32 = WM_APP + 35;
pub const RESTART: u32 = WM_APP + 36;
pub const SHOW_USAGE: u32 = WM_APP + 37;
const SECTIONS: [(i32, &str); 10] = [
    (GENERAL, "General"),
    (MODELS, "Models"),
    (APPEARANCE, "Appearance"),
    (NOTIFICATION_SECTION, "Notifications"),
    (PERSONALIZATION, "Personalization"),
    (WORKFLOW, "Workflow"),
    (INTERFACE, "Access & window"),
    (CONNECTIONS, "Connections"),
    (USAGE_SECTION, "Usage"),
    (ACCOUNT, "Account"),
];
const EFFORTS: [(&str, &str); 9] = [
    ("", "Model default"),
    ("none", "None"),
    ("minimal", "Minimal"),
    ("low", "Low"),
    ("medium", "Medium"),
    ("high", "High"),
    ("xhigh", "Extra high"),
    ("max", "Max"),
    ("ultra", "Ultra"),
];
const TASKS: i32 = 2243;
const ACCOUNT_SETTINGS: i32 = 2240;
thread_local! {
static MODEL_CATALOG: RefCell<Vec<(String, String)>> = const{RefCell::new(Vec::new())};
static EFFORT_CATALOG: RefCell<Vec<String>> = const{RefCell::new(Vec::new())};
static MODEL_CHOICES: RefCell<Vec<(String, String)>> = const{RefCell::new(Vec::new())};
static PLAN:RefCell<String>=const{RefCell::new(String::new())};}
const PRESET: i32 = 2242;
const PLACEMENT: i32 = 2241;
const MODE: i32 = 2200;
const IMAGE: i32 = 2201;
const PHOTO: i32 = 2202;
const COLORS: i32 = 2210;
const SCROLLBAR_COLOR: i32 = 2215;
const SCROLLBAR_AUTO: i32 = 2216;
const TBM_GETPOS: u32 = WM_USER;
const BACKGROUND: i32 = 2230;
const TRANSPARENCY: i32 = 2231;
const BLUR: i32 = 2232;
const TRANS_VALUE: i32 = 2233;
const BLUR_VALUE: i32 = 2234;
const RESET: i32 = 2220;
const LABELS: [&str; 5] = ["Canvas", "Sidebar", "Panels", "Text", "Accent"];
struct Dropdown {
    labels: Vec<String>,
    selected: usize,
}
type Dropdowns = HashMap<i32, Dropdown>;

struct SearchEntry {
    group: i32,
    title: String,
    target: i32,
    row: i32,
}
struct SearchIndex {
    entries: Vec<SearchEntry>,
    visible: Vec<usize>,
    return_to: i32,
}

unsafe fn search_state(h: H) -> *mut SearchIndex {
    GetPropW(h, wide(SEARCH_INDEX).as_ptr()) as *mut SearchIndex
}

fn matches_setting(title: &str, section: &str, query: &str) -> bool {
    let label = format!("{section} {title}").to_lowercase();
    query.split_whitespace().all(|word| label.contains(word))
}

unsafe fn search_settings(h: H) {
    let state = search_state(h);
    if state.is_null() {
        return;
    }
    let search = GetDlgItem(h, SEARCH);
    let query = text(search).trim().to_lowercase();
    let list = GetDlgItem(h, SEARCH_RESULTS);
    let current = GetPropW(h, wide(SECTION_PROPERTY).as_ptr()) as i32;
    if query.is_empty() {
        if current == SEARCH_GROUP {
            section(h, (*state).return_to);
        }
        return;
    }
    if current != SEARCH_GROUP {
        (*state).return_to = current;
    }
    section(h, SEARCH_GROUP);
    let index = &mut *state;
    index.visible.clear();
    SendMessageW(list, WM_SETREDRAW, 0, 0);
    SendMessageW(list, LB_RESETCONTENT, 0, 0);
    for (i, item) in index.entries.iter().enumerate() {
        let Some((_, section)) = SECTIONS.iter().find(|(group, _)| *group == item.group) else {
            continue;
        };
        if matches_setting(&item.title, section, &query) {
            let label = format!("{section}    /    {}", item.title);
            if SendMessageW(list, LB_ADDSTRING, 0, wide(&label).as_ptr() as isize) >= 0 {
                index.visible.push(i);
            }
        }
    }
    if index.visible.is_empty() {
        SendMessageW(
            list,
            LB_ADDSTRING,
            0,
            wide("No settings match.").as_ptr() as isize,
        );
    }
    SendMessageW(list, WM_SETREDRAW, 1, 0);
    InvalidateRect(list, std::ptr::null(), 1);
}

unsafe fn navigate(h: H, target: i32) {
    set(GetDlgItem(h, SEARCH), "");
    section(h, target);
    match target {
        GENERAL => updates::opened(h),
        CONNECTIONS => {
            PostMessageW(GetParent(h), remote::COMMAND, remote::REFRESH, 0);
        }
        USAGE_SECTION => {
            if !antigravity::requested() {
                PostMessageW(GetParent(h), usage_page::COMMAND, usage_page::OPEN, 0);
            }
        }
        _ => {}
    }
}

unsafe extern "system" fn search_results_proc(
    list: H,
    message: u32,
    wp: usize,
    lp: isize,
    id: usize,
    _: usize,
) -> isize {
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass};
    if message == WM_NCDESTROY {
        RemoveWindowSubclass(list, Some(search_results_proc), id);
    }
    if message == WM_LBUTTONUP && SendMessageW(list, LB_ITEMFROMPOINT, 0, lp) >> 16 == 0 {
        PostMessageW(
            GetParent(list),
            WM_COMMAND,
            GetDlgCtrlID(list) as usize | ((LBN_DBLCLK as usize) << 16),
            0,
        );
    }
    DefSubclassProc(list, message, wp, lp)
}

unsafe fn open_search_result(h: H) {
    let index = search_state(h);
    if index.is_null() {
        return;
    }
    let row = SendDlgItemMessageW(h, SEARCH_RESULTS, LB_GETCURSEL, 0, 0) as usize;
    let state = &*index;
    let Some(entry) = state.visible.get(row).and_then(|&i| state.entries.get(i)) else {
        return;
    };
    let candidate = if entry.target != 0 {
        entry.target
    } else {
        state
            .entries
            .iter()
            .find(|item| {
                item.group == entry.group && item.target != 0 && (item.row - entry.row).abs() <= 4
            })
            .map_or(entry.group, |item| item.target)
    };
    let group = entry.group;
    navigate(h, group);
    let result = GetDlgItem(h, candidate);
    SetFocus(
        if result != 0 && GetWindowLongPtrW(result, GWL_STYLE) & WS_DISABLED as isize == 0 {
            result
        } else {
            GetDlgItem(h, group)
        },
    );
}

fn set_catalog(catalog: &[Model]) {
    MODEL_CATALOG.with(|stored| {
        *stored.borrow_mut() = catalog
            .iter()
            .map(|model| (model.key.clone(), model.name.clone()))
            .collect();
    });
    EFFORT_CATALOG.with(|stored| {
        let mut efforts = stored.borrow_mut();
        *efforts = EFFORTS.iter().skip(1).rev().map(|(id, _)| (*id).into()).collect();
        for effort in catalog.iter().flat_map(|model| &model.efforts) {
            if !effort.is_empty() && !efforts.contains(effort) {
                efforts.push(effort.clone());
            }
        }
    });
}

fn rebuild_model_choices(settings: &theme::GeneralSettings) {
    MODEL_CHOICES.with(|choices| {
        let mut choices = choices.borrow_mut();
        choices.clear();
        let (label, fallback) = if antigravity::requested() {
            ("Use Antigravity default", "")
        } else {
            ("Use Codex account default", "gpt-6.2-sol")
        };
        choices.push((String::new(), label.into()));
        MODEL_CATALOG.with(|catalog| {
            choices.extend(
                catalog
                    .borrow()
                    .iter()
                    .filter(|(key, _)| settings.visibility.visible(key, settings.selected_model()))
                    .cloned(),
            );
        });
        for id in [settings.selected_model(), fallback] {
            if settings.visibility.visible(id, settings.selected_model())
                && !choices.iter().any(|(key, _)| key == id)
            {
                choices.push((id.to_owned(), id.to_owned()));
            }
        }
    });
}

unsafe fn refresh_model_choices(h: H, settings: &theme::GeneralSettings) {
    rebuild_model_choices(settings);
    MODEL_CHOICES.with(|choices| {
        let choices = choices.borrow();
        let chosen = choices
            .iter()
            .position(|(id, _)| id == settings.selected_model())
            .unwrap_or(0);
        let list = (*dropdowns(h))
            .get_mut(&GENERAL_MODEL)
            .expect("default model setting exists");
        list.labels = choices.iter().map(|(_, label)| label.clone()).collect();
        select_choice(h, GENERAL_MODEL, chosen);
    });
}

unsafe extern "system" fn visibility_list_proc(
    list: H,
    message: u32,
    w: usize,
    l: isize,
    id: usize,
    _: usize,
) -> isize {
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass};
    if message == WM_NCDESTROY {
        RemoveWindowSubclass(list, Some(visibility_list_proc), id);
    }
    if message == WM_GETDLGCODE && l != 0 && (*(l as *const MSG)).wParam == 0x20 {
        return DLGC_WANTMESSAGE as isize;
    }
    let activate = message == WM_KEYDOWN && w == 0x20 && l & (1 << 30) == 0
        || message == WM_LBUTTONUP && SendMessageW(list, LB_ITEMFROMPOINT, 0, l) >> 16 == 0;
    let result = DefSubclassProc(list, message, w, l);
    if activate {
        PostMessageW(
            GetParent(list),
            WM_COMMAND,
            GetDlgCtrlID(list) as usize | ((MODEL_ACTIVATED as usize) << 16),
            0,
        );
    }
    result
}

unsafe fn refresh_model_rows(h: H, settings: &theme::GeneralSettings) {
    let list = GetDlgItem(h, MODEL_LIST);
    let visible = GetWindowLongPtrW(list, GWL_STYLE) & WS_VISIBLE as isize != 0;
    let before = SendMessageW(list, LB_GETCURSEL, 0, 0);
    let selected = if before >= 0 {
        SendMessageW(list, LB_GETITEMDATA, before as usize, 0)
    } else {
        -1
    };
    if visible {
        SendMessageW(list, WM_SETREDRAW, 0, 0);
    }
    SendMessageW(list, LB_RESETCONTENT, 0, 0);
    let mut shown = 0;
    let mut hidden = 0;
    MODEL_CATALOG.with(|catalog| {
        let catalog = catalog.borrow();
        for (index, (key, name)) in catalog.iter().enumerate() {
            let in_picker = settings.visibility.visible(key, settings.selected_model());
            shown += usize::from(in_picker);
            hidden += usize::from(!in_picker);
            let status = if key == settings.selected_model() {
                "Default for new chats"
            } else if in_picker {
                "Shown in picker"
            } else {
                "Hidden from picker"
            };
            let row = SendMessageW(
                list,
                LB_ADDSTRING,
                0,
                wide(&format!("{name}\t{status}")).as_ptr() as isize,
            );
            if row >= 0 {
                SendMessageW(list, LB_SETITEMDATA, row as usize, index as isize);
                if index as isize == selected {
                    SendMessageW(list, LB_SETCURSEL, row as usize, 0);
                }
            }
        }
    });
    set(
        GetDlgItem(h, MODEL_COUNT),
        &format!("Models · {shown} shown · {hidden} hidden"),
    );
    if SendMessageW(list, LB_GETCOUNT, 0, 0) == 0 {
        let msg = "Waiting for the model catalog…";
        SendMessageW(list, LB_ADDSTRING, 0, wide(msg).as_ptr() as isize);
        SendMessageW(list, LB_SETITEMDATA, 0, -1);
    }
    if visible {
        SendMessageW(list, WM_SETREDRAW, 1, 0);
        InvalidateRect(list, std::ptr::null(), 1);
    }
}

unsafe fn selected_model(h: H) -> Option<String> {
    let list = GetDlgItem(h, MODEL_LIST);
    let row = SendMessageW(list, LB_GETCURSEL, 0, 0);
    if row < 0 {
        return None;
    }
    let index = SendMessageW(list, LB_GETITEMDATA, row as usize, 0);
    MODEL_CATALOG.with(|catalog| {
        catalog
            .borrow()
            .get(index as usize)
            .map(|(key, _)| key.clone())
    })
}

unsafe fn refresh_effort_rows(h: H, settings: &theme::GeneralSettings) {
    let list = GetDlgItem(h, EFFORT_LIST);
    let selected = SendMessageW(list, LB_GETCURSEL, 0, 0);
    let top = SendMessageW(list, LB_GETTOPINDEX, 0, 0);
    let visible = GetWindowLongPtrW(list, GWL_STYLE) & WS_VISIBLE as isize != 0;
    if visible {
        SendMessageW(list, WM_SETREDRAW, 0, 0);
    }
    SendMessageW(list, LB_RESETCONTENT, 0, 0);
    EFFORT_CATALOG.with(|catalog| {
        for effort in catalog.borrow().iter() {
            let name = models::effort_title(effort);
            let status = if settings.hidden_efforts.contains(effort) {
                "Hidden from picker"
            } else {
                "Shown in picker"
            };
            let caption = wide(&format!("{name}\t{status}"));
            SendMessageW(list, LB_ADDSTRING, 0, caption.as_ptr() as isize);
        }
    });
    SendMessageW(list, LB_SETCURSEL, selected as usize, 0);
    SendMessageW(list, LB_SETTOPINDEX, top as usize, 0);
    if visible {
        SendMessageW(list, WM_SETREDRAW, 1, 0);
        InvalidateRect(list, std::ptr::null(), 1);
    }
}

unsafe fn toggle_effort(h: H, draft: &mut Settings) {
    read_selections(h, draft);
    let row = SendDlgItemMessageW(h, EFFORT_LIST, LB_GETCURSEL, 0, 0);
    EFFORT_CATALOG.with(|catalog| {
        if let Some(effort) = catalog.borrow().get(row as usize) {
            if !draft.general.hidden_efforts.remove(effort) {
                draft.general.hidden_efforts.insert(effort.clone());
            }
        }
    });
    refresh_effort_rows(h, &draft.general);
}

unsafe extern "system" fn slider_proc(window: H, message: u32, w: usize, l: isize, id: usize, _: usize) -> isize {
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass};
    match message {
        WM_ERASEBKGND => return 1,
        WM_PRINTCLIENT => {
            appearance::settings_slider(window, w as HDC);
            return 0;
        }
        WM_PAINT => {
            let mut paint: PAINTSTRUCT = zeroed();
            let dc = BeginPaint(window, &mut paint);
            appearance::settings_slider(window, dc);
            EndPaint(window, &paint);
            return 0;
        }
        WM_NCDESTROY => {
            RemoveWindowSubclass(window, Some(slider_proc), id);
        }
        _ => {}
    }
    DefSubclassProc(window, message, w, l)
}

unsafe fn toggle_model(h: H, draft: &mut Settings) {
    read_selections(h, draft);
    if let Some(key) = selected_model(h).filter(|key| key != draft.general.selected_model()) {
        let visible = draft.general.visibility.visible(&key, draft.general.selected_model());
        draft.general.visibility.set(&key, !visible);
        refresh_model_choices(h, &draft.general);
        refresh_model_rows(h, &draft.general);
    }
}

pub unsafe fn refresh_catalog(h: H, models: &[Model], draft: &mut Settings) {
    read_selections(h, draft);
    let selected = selected_model(h);
    set_catalog(models);
    refresh_model_choices(h, &draft.general);
    refresh_model_rows(h, &draft.general);
    refresh_effort_rows(h, &draft.general);
    SendDlgItemMessageW(
        h,
        MODEL_LIST,
        LB_SETCURSEL,
        selected.as_deref().and_then(|id| models.iter().position(|model| model.key == id)).unwrap_or(usize::MAX),
        0,
    );
}

unsafe fn dropdowns(h: H) -> *mut Dropdowns {
    GetPropW(h, wide(CHOICES_PROPERTY).as_ptr()) as *mut Dropdowns
}
unsafe fn current_choice(h: H, id: i32) -> usize {
    (&*dropdowns(h))[&id].selected
}
unsafe fn select_choice(h: H, id: i32, selected: usize) {
    let list = (*dropdowns(h))
        .get_mut(&id)
        .expect("settings choice exists");
    if let Some(label) = list.labels.get(selected) {
        list.selected = selected;
        set(GetDlgItem(h, id), label);
    }
}
unsafe fn choose_option(h: H, id: i32) -> Option<usize> {
    let child = GetDlgItem(h, id);
    let (labels, selected) = {
        let list = &(&*dropdowns(h))[&id];
        (list.labels.clone(), list.selected)
    };
    let mut rect: RECT = zeroed();
    GetWindowRect(child, &mut rect);
    let choice = chatmenu::themed_popup_width(
        h,
        child,
        0,
        (rect.right - rect.left - 4).max(0) as u32,
        |menu| {
            for (i, label) in labels.iter().enumerate() {
                let marker = if i == selected { "✓" } else { "" };
                chatmenu::add_row(menu, i + 1, label, marker, false, 0);
            }
        },
    );
    choice.checked_sub(1)
}

fn swatch(c: u32) -> String {
    format!(
        "#{:02X}{:02X}{:02X}",
        c & 255,
        (c >> 8) & 255,
        (c >> 16) & 255
    )
}
unsafe fn sync_scrollbar(h: H, s: &Settings) {
    let color = swatch(s.scrollbar_color(false));
    let label = if s.scrollbar_colors[s.preset].is_some() {
        color
    } else {
        format!("Auto · {color}")
    };
    set(GetDlgItem(h, SCROLLBAR_COLOR), &label);
    InvalidateRect(GetDlgItem(h, SCROLLBAR_COLOR), std::ptr::null(), 1);
}
unsafe fn choose_color(h: H, color: u32) -> Option<u32> {
    let mut custom = [0xffffff; 16];
    let mut dialog: CHOOSECOLORW = zeroed();
    dialog.lStructSize = std::mem::size_of_val(&dialog) as u32;
    dialog.hwndOwner = h;
    dialog.rgbResult = color;
    dialog.lpCustColors = custom.as_mut_ptr();
    dialog.Flags = CC_FULLOPEN | CC_RGBINIT | CC_ENABLEHOOK;
    dialog.lpfnHook = Some(color_picker_hook);
    (ChooseColorW(&mut dialog) != 0).then_some(dialog.rgbResult)
}

unsafe extern "system" fn color_picker_hook(h: H, message: u32, w: usize, l: isize) -> usize {
    unsafe extern "system" fn style_control(window: H, _: isize) -> i32 {
        let mut class = [0u16; 16];
        let len = GetClassNameW(window, class.as_mut_ptr(), class.len() as i32);
        let class = String::from_utf16_lossy(&class[..len as usize]);
        let style = GetWindowLongPtrW(window, GWL_STYLE) as i32 & BS_TYPEMASK;
        if class.eq_ignore_ascii_case("Edit") {
            shortcuts::install_select_all(window);
        } else if class.eq_ignore_ascii_case("Button") && matches!(style, BS_PUSHBUTTON | BS_DEFPUSHBUTTON) {
            SendMessageW(window, BM_SETSTYLE, BS_OWNERDRAW as usize, 1);
            appearance::install_hover(window);
        }
        1
    }
    match message {
        WM_INITDIALOG => {
            appearance::popup_chrome(h);
            EnumChildWindows(h, Some(style_control), 0);
            SendMessageW(h, DM_SETDEFID, IDOK as usize, 0);
            0
        }
        WM_SETTINGCHANGE | WM_THEMECHANGED => {
            appearance::refresh_popup(h);
            0
        }
        WM_CTLCOLORDLG | WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORBTN => {
            appearance::options_color(w as HDC) as usize
        }
        WM_MEASUREITEM if l != 0 && chatmenu::measure(h, l) => 1,
        WM_DRAWITEM if l != 0 => {
            if chatmenu::draw(l) {
                return 1;
            }
            let item = &*(l as *const DRAWITEMSTRUCT);
            if item.CtlType != ODT_BUTTON {
                return 0;
            }
            let style = if item.CtlID as i32 == IDOK {
                appearance::SettingsButton::Primary
            } else {
                appearance::SettingsButton::Action
            };
            appearance::settings_button(item, None, style);
            1
        }
        _ => 0,
    }
}
unsafe fn section(h: H, selected: i32) {
    if selected != USAGE_SECTION {
        usage_web::close();
    }
    SetPropW(h, wide(SECTION_PROPERTY).as_ptr(), selected as isize);
    for (id, _) in SECTIONS {
        InvalidateRect(GetDlgItem(h, id), std::ptr::null(), 0);
    }
    let mut child = GetWindow(h, GW_CHILD);
    let account_view = usage_web::active(GetDlgItem(h, usage_page::BROWSER));
    let antigravity = antigravity::requested();
    while child != 0 {
        let group = GetWindowLongPtrW(child, GWLP_USERDATA) as i32;
        let id = GetDlgCtrlID(child);
        let allowed = match id {
            usage_page::BROWSER | usage_page::SIGN_IN => !antigravity && account_view,
            usage_page::PANEL | usage_page::HISTORY => !antigravity && !account_view,
            usage_page::WEB | usage_page::REFRESH | usage_page::FILTER | usage_page::GROUP
            | usage_page::RANGE | usage_page::PREVIEW_LIMIT | usage_page::REDEEM => !antigravity,
            ANTIGRAVITY_USAGE | GOOGLE_AI_CREDITS | ANTIGRAVITY_OPEN_USAGE | ANTIGRAVITY_QUOTA_HELP => antigravity,
            _ => true,
        };
        ShowWindow(
            child,
            if (group == 0 || selected == group) && allowed {
                SW_SHOWNA
            } else {
                SW_HIDE
            },
        );
        child = GetWindow(child, GW_HWNDNEXT);
    }
}
unsafe fn parse_percent(h: H, field: i32, fallback: u8) -> u8 {
    text(GetDlgItem(h, field))
        .trim()
        .trim_end_matches('%')
        .trim()
        .parse::<i64>()
        .map_or(fallback, |amount| amount.clamp(0, 100) as u8)
}

unsafe fn refresh_apply(h: H, draft: &Settings) {
    let old = GetPropW(h, wide(LAST_APPLIED).as_ptr()) as *const Settings;
    if old.is_null() {
        return;
    }
    let mut current = draft.clone();
    current.transparency = parse_percent(h, TRANS_VALUE, current.transparency);
    current.blur = parse_percent(h, BLUR_VALUE, current.blur);
    read_selections(h, &mut current);
    let saved = &current == &*old;
    let property = wide(SHOW_SAVED);
    let previous = GetPropW(h, property.as_ptr()) != 0;
    if previous == saved {
        return;
    }
    if saved {
        SetPropW(h, property.as_ptr(), 1);
    } else {
        RemovePropW(h, property.as_ptr());
    }
    let button = GetDlgItem(h, IDOK);
    set(button, if saved { "Applied" } else { "Apply" });
    InvalidateRect(button, std::ptr::null(), 0);
}

unsafe fn remember_apply(h: H, settings: &Settings) {
    let property = wide(LAST_APPLIED);
    let saved = Box::into_raw(Box::new(settings.clone()));
    let previous = RemovePropW(h, property.as_ptr()) as *mut Settings;
    if !previous.is_null() {
        drop(Box::from_raw(previous));
    }
    if SetPropW(h, property.as_ptr(), saved as isize) == 0 {
        drop(Box::from_raw(saved));
    }
    refresh_apply(h, settings);
}

unsafe fn read_percent(h: H, s: &mut Settings, field: i32) {
    let (value, slider) = match field {
        TRANS_VALUE => {
            let value = parse_percent(h, field, s.transparency);
            s.transparency = value;
            (value, TRANSPARENCY)
        }
        BLUR_VALUE => {
            let value = parse_percent(h, field, s.blur);
            s.blur = value;
            (value, BLUR)
        }
        _ => return,
    };
    let edit = GetDlgItem(h, field);
    let normalized = format!("{value}%");
    if text(edit) != normalized {
        set(edit, &normalized);
    }
    SendDlgItemMessageW(h, slider, TBM_SETPOS, 1, value as isize);
}

unsafe fn read_general(h: H, s: &mut Settings) {
    read_percent(h, s, TRANS_VALUE);
    read_percent(h, s, BLUR_VALUE);
    read_selections(h, s);
}

unsafe fn reset_draft(h: H, draft: &mut Settings) {
    *draft = Settings::default();
    sync(h, draft);
}

unsafe fn read_selections(h: H, s: &mut Settings) {
    let read = |id| current_choice(h, id);
    MODEL_CHOICES.with(|choices| {
        if let Some((id, _)) = choices.borrow().get(read(GENERAL_MODEL)) {
            if antigravity::requested() { s.general.antigravity_model.clone_from(id); }
            else { s.general.model.clone_from(id); }
        }
    });
    if let Some((id, _)) = EFFORTS.get(read(GENERAL_EFFORT)) {
        if antigravity::requested() { s.general.antigravity_effort = (*id).into(); }
        else { s.general.effort = (*id).into(); }
    }
    s.general.content_font = (read(CONTENT_SIZE).min(16) + 10) as u32;
    s.general.content_face = theme::FontFamily::from_index(read(CONTENT_FACE));
    s.general.code_font = (read(CODE_SIZE).min(16) + 10) as u32;
    s.general.notifications = theme::CompletionAlerts::from_index(read(NOTIFICATIONS));
    s.workflow.prevent_sleep = read(KEEP_AWAKE) == 1;
    s.workflow.color_diff_markers = read(DIFF_MARKERS) == 1;
    s.workflow.context_usage = read(CONTEXT_USAGE) == 1;
    s.workflow.steer_followups = read(FOLLOW_UP) == 1;
    s.client.ui_font_size = (read(UI_SIZE).min(6) + 12) as u32;
    s.client.ui_face = theme::FontFamily::from_index(read(UI_FACE));
    s.client.reduce_motion = read(REDUCE_MOTION) == 1;
    if let value @ 0..=2 = read(PERMISSION_DEFAULT) {
        s.client.default_permissions = value;
    }
    s.client.permission_notifications = read(PERMISSION_NOTIFICATIONS) == 1;
    s.client.notification_sound = theme::NotificationSound::from_index(read(NOTIFICATION_SOUND));
    s.client.close_to_tray = read(CLOSE_TO_TRAY) == 1;
    s.client.antigravity = read(ANTIGRAVITY) == 1;
    s.client.default_harness = theme::Harness::from_index(read(DEFAULT_HARNESS));
    s.client.pointer_cursors = read(POINTER_CURSORS) == 1;
    s.auto_usage = read(USAGE_AUTO) == 1;
    s.startup = (read(MODE).min(2)) as u32;
}
unsafe fn sync(h: H, s: &Settings) {
    refresh_model_choices(h, &s.general);
    refresh_model_rows(h, &s.general);
    refresh_effort_rows(h, &s.general);
    let effort = EFFORTS
        .iter()
        .position(|(id, _)| *id == s.general.selected_effort())
        .unwrap_or(0);
    select_choice(h, GENERAL_EFFORT, effort);
    select_choice(h, CONTENT_SIZE, (s.general.content_font - 10) as usize);
    select_choice(h, CONTENT_FACE, s.general.content_face.index());
    select_choice(h, UI_FACE, s.client.ui_face.index());
    select_choice(h, CODE_SIZE, (s.general.code_font - 10) as usize);
    select_choice(h, NOTIFICATIONS, s.general.notifications as usize);
    for (id, selection) in [
        (KEEP_AWAKE, s.workflow.prevent_sleep as usize),
        (DIFF_MARKERS, s.workflow.color_diff_markers as usize),
        (CONTEXT_USAGE, s.workflow.context_usage as usize),
        (FOLLOW_UP, s.workflow.steer_followups as usize),
        (UI_SIZE, s.client.ui_font_size.saturating_sub(12) as usize),
        (REDUCE_MOTION, s.client.reduce_motion as usize),
        (PERMISSION_DEFAULT, s.client.default_permissions),
        (
            PERMISSION_NOTIFICATIONS,
            s.client.permission_notifications as usize,
        ),
        (NOTIFICATION_SOUND, s.client.notification_sound as usize),
        (CLOSE_TO_TRAY, s.client.close_to_tray as usize),
        (ANTIGRAVITY, s.client.antigravity as usize),
        (DEFAULT_HARNESS, s.client.default_harness as usize),
        (POINTER_CURSORS, s.client.pointer_cursors as usize),
        (USAGE_AUTO, s.auto_usage as usize),
    ] {
        select_choice(h, id, selection);
    }
    set(GetDlgItem(h, DEFAULT_WORKSPACE), &s.workflow.workspace);
    set(GetDlgItem(h, DATA_DIRECTORY), &s.workflow.data_dir);
    select_choice(h, PRESET, s.preset);
    select_choice(h, MODE, s.startup as usize);
    select_choice(h, PLACEMENT, s.placement);
    EnableWindow(GetDlgItem(h, PLACEMENT), s.background as i32);
    set(
        GetDlgItem(h, IMAGE),
        if !s.background {
            "No background"
        } else if s.image.is_empty() {
            "Luminous Jellyfish (default)"
        } else {
            &s.image
        },
    );
    set(
        GetDlgItem(h, BACKGROUND),
        if s.background {
            "Remove background"
        } else {
            "Restore background"
        },
    );
    for (slider, label, value) in [
        (TRANSPARENCY, TRANS_VALUE, s.transparency),
        (BLUR, BLUR_VALUE, s.blur),
    ] {
        SendDlgItemMessageW(h, slider, TBM_SETPOS, 1, value as isize);
        set(GetDlgItem(h, label), &format!("{value}%"));
        EnableWindow(GetDlgItem(h, slider), s.background as i32);
    }
    for (i, c) in s.colors.iter().enumerate() {
        set(GetDlgItem(h, COLORS + i as i32), &swatch(*c));
    }
    sync_scrollbar(h, s);
}
unsafe extern "system" fn dialog(h: H, m: u32, w: usize, l: isize) -> isize {
    if m == WM_INITDIALOG {
        SetWindowLongPtrW(h, GWLP_USERDATA, l);
        let antigravity = Box::into_raw(Box::new(AntigravityAccount::default()));
        if SetPropW(h, wide(ANTIGRAVITY_ACCOUNT).as_ptr(), antigravity as isize) == 0 {
            drop(Box::from_raw(antigravity));
        }
        set(h, "Codex Lite options");
        let dpi = windows_sys::Win32::UI::HiDpi::GetDpiForWindow(h).max(96);
        let mut parent: RECT = zeroed();
        GetClientRect(GetParent(h), &mut parent);
        let scale = (dpi as i32)
            .min(parent.bottom.max(432) * 96 / 485)
            .min(parent.right.max(710) * 96 / 706);
        let px = |size| size * scale / 96;
        SetPropW(h, wide(SCALE_PROPERTY).as_ptr(), scale as isize);
        let lists = Box::into_raw(Box::new(Dropdowns::new()));
        if SetPropW(h, wide(CHOICES_PROPERTY).as_ptr(), lists as isize) == 0 {
            drop(Box::from_raw(lists));
            return 0;
        }
        let (ui_face, ui_font_size) =
            theme::client(|settings| (settings.ui_face.name(), settings.ui_font_size as i32));
        let font = app_font(ui_face, px(ui_font_size), 400);
        let font = if font != 0 {
            SetPropW(h, wide(FONT_PROPERTY).as_ptr(), font);
            font
        } else {
            GetStockObject(DEFAULT_GUI_FONT)
        };
        let mut search_index = Box::new(SearchIndex {
            entries: Vec::new(),
            visible: Vec::new(),
            return_to: GENERAL,
        });
        let index = &mut *search_index as *mut SearchIndex;
        let group = std::cell::Cell::new(0);
        let make = |class: &str, title: &str, style: u32, id: i32, x, y, w, height| {
            let child = control(h, class, title, style, id as usize, font);
            if group.get() != 0
                && group.get() != SEARCH_GROUP as isize
                && !title.is_empty()
                && matches!(class, "STATIC" | "BUTTON")
            {
                let label = title.trim_end_matches(['…', '↗', ' ']).to_owned();
                (*index).entries.push(SearchEntry {
                    group: group.get() as i32,
                    title: label,
                    target: if class == "BUTTON" { id } else { 0 },
                    row: y,
                });
            }
            SetWindowLongPtrW(child, GWLP_USERDATA, group.get());
            MoveWindow(child, px(x), px(y), px(w), px(height), 0);
            child
        };
        let button_at = |title: &str, id, x, y, w, height| {
            let child = make(
                "BUTTON",
                title,
                WS_TABSTOP | BS_OWNERDRAW as u32,
                id,
                x,
                y,
                w,
                height,
            );
            appearance::install_hover(child);
            child
        };
        let button = |title: &str, id, x, y, w| button_at(title, id, x, y, w, 32);
        let label = |title, x, y, w| {
            make(
                "STATIC",
                title,
                SS_CENTERIMAGE | SS_NOPREFIX,
                0,
                x,
                y,
                w,
                32,
            )
        };
        let dropdown_at = |id, x, y, w, height, choices: &[&str]| {
            (*lists).insert(
                id,
                Dropdown {
                    labels: choices.iter().map(|choice| (*choice).into()).collect(),
                    selected: 0,
                },
            );
            button_at(choices.first().copied().unwrap_or(""), id, x, y, w, height)
        };
        let dropdown = |id, x, y, w, choices: &[&str]| dropdown_at(id, x, y, w, 32, choices);
        let heading_font = app_font(ui_face, px(21), 600);
        SetPropW(h, wide(HEADING_FONT_PROPERTY).as_ptr(), heading_font);
        let heading = |title| {
            let control = make(
                "STATIC",
                title,
                SS_CENTERIMAGE | SS_NOPREFIX,
                0,
                222,
                25,
                435,
                38,
            );
            SendMessageW(control, WM_SETFONT, heading_font as usize, 0);
        };

        let title = make(
            "STATIC",
            "Settings",
            SS_CENTER | SS_CENTERIMAGE | SS_NOPREFIX,
            0,
            12,
            23,
            174,
            32,
        );
        let title_font = app_font(ui_face, px(24), 600);
        SetPropW(h, wide(TITLE_FONT_PROPERTY).as_ptr(), title_font);
        SendMessageW(title, WM_SETFONT, title_font as usize, 0);
        let search = make(
            "EDIT",
            "",
            WS_TABSTOP | (ES_CENTER | ES_MULTILINE) as u32,
            SEARCH,
            14,
            70,
            170,
            29,
        );
        appearance::install_search_style(search);
        SendMessageW(search, EM_SETLIMITTEXT, 90, 0);
        let tab_font = app_font(ui_face, px(ui_font_size + 2), FW_NORMAL as i32);
        let tab_font =
            if tab_font != 0 && SetPropW(h, wide(TAB_FONT_PROPERTY).as_ptr(), tab_font) != 0 {
                tab_font
            } else {
                if tab_font != 0 {
                    DeleteObject(tab_font);
                }
                font
            };
        for (i, (id, name)) in SECTIONS.into_iter().enumerate() {
            let nav = make(
                "BUTTON",
                name,
                WS_TABSTOP | BS_OWNERDRAW as u32,
                id,
                12,
                108 + i as i32 * 31,
                174,
                28,
            );
            SendMessageW(nav, WM_SETFONT, tab_font as usize, 0);
            appearance::install_hover(nav);
        }
        button("Back", IDCANCEL, 12, BACK_TOP, 174);
        button("Apply", IDOK, 222, 464, 109);
        button("Reset defaults", RESET, 544, 464, 130);

        group.set(GENERAL as isize);
        heading("General");
        let sizes: Vec<_> = (10..=26).map(|n| format!("{n} px")).collect();
        let size_labels: Vec<_> = sizes.iter().map(String::as_str).collect();
        let ui_sizes: Vec<_> = (12..=18).map(|n| format!("{n} px")).collect();
        let ui_size_labels: Vec<_> = ui_sizes.iter().map(String::as_str).collect();
        let setting_label = |title, y| {
            make(
                "STATIC",
                title,
                SS_CENTERIMAGE | SS_NOPREFIX,
                0,
                216,
                y,
                200,
                24,
            );
        };
        let setting_choice = |id, title, y, choices: &[&str]| {
            setting_label(title, y);
            dropdown_at(id, 419, y, 255, 24, choices);
        };
        for (id, title, y, choices) in [
            (
                CONTENT_FACE,
                "Content font",
                70,
                &theme::FontFamily::NAMES[..],
            ),
            (
                CONTENT_SIZE,
                "Content font size",
                95,
                size_labels.as_slice(),
            ),
            (UI_FACE, "UI font", 120, &theme::FontFamily::NAMES),
            (UI_SIZE, "UI font size", 145, ui_size_labels.as_slice()),
            (CODE_SIZE, "Code font size", 170, size_labels.as_slice()),
            (
                USAGE_AUTO,
                "Auto-refresh usage",
                195,
                &["Off", "Every 5 minutes"][..],
            ),
            (
                MODE,
                "Start with Windows",
                220,
                &[
                    "Off",
                    "Open normally at sign-in",
                    "Start minimized at sign-in",
                ][..],
            ),
        ] {
            setting_choice(id, title, y, choices);
        }

        setting_label("Default workspace", 245);
        button_at("", DEFAULT_WORKSPACE, 419, 245, 255, 24);
        setting_label("App data folder", 270);
        button_at("", DATA_DIRECTORY, 419, 270, 255, 24);
        make(
            "STATIC",
            "App data folder changes apply after restart.",
            SS_NOPREFIX | SS_CENTERIMAGE,
            WORKSPACE_NOTE,
            216,
            299,
            510,
            24,
        );
        button_at("Check for updates", updates::BUTTON, 419, 334, 255, 24);
        make(
            "STATIC",
            "",
            SS_NOPREFIX,
            updates::STATUS,
            216,
            359,
            458,
            19,
        );
        button_at("Restart App", RESTART_BUTTON, 419, 379, 255, 24);

        group.set(MODELS as isize);
        heading("Models");
        MODEL_CHOICES.with(|choices| {
            let choices = choices.borrow();
            let labels: Vec<_> = choices.iter().map(|(_, label)| label.as_str()).collect();
            setting_choice(GENERAL_MODEL, "Default model", 70, &labels);
        });
        let effort_labels: Vec<_> = EFFORTS.iter().map(|(_, label)| *label).collect();
        setting_choice(
            GENERAL_EFFORT,
            "Default thinking strength",
            97,
            &effort_labels,
        );
        label("Choose what appears in the composer picker.", 216, 125, 455);
        make(
            "STATIC",
            "",
            SS_CENTERIMAGE | SS_NOPREFIX,
            MODEL_COUNT,
            216,
            MODEL_COUNT_TOP,
            229,
            25,
        );
        make(
            "STATIC", "Thinking strengths", SS_CENTERIMAGE | SS_NOPREFIX,
            EFFORT_HEADING, 455, MODEL_COUNT_TOP, 179, 25,
        );
        for (id, x, width) in [(MODEL_LIST, 216, 229), (EFFORT_LIST, 455, 179)] {
            let list = make(
                "LISTBOX",
                "",
                WS_TABSTOP
                    | WS_VSCROLL
                    | (LBS_NOTIFY | LBS_HASSTRINGS | LBS_NOINTEGRALHEIGHT | LBS_OWNERDRAWFIXED) as u32,
                id,
                x,
                MODEL_LIST_TOP,
                width,
                143,
            );
            SendMessageW(list, LB_SETITEMHEIGHT, 0, px(46) as isize);
            appearance::install_hover(list);
            windows_sys::Win32::UI::Shell::SetWindowSubclass(
                list,
                Some(visibility_list_proc),
                id as usize,
                0,
            );
        }
        group.set(WORKFLOW as isize);
        heading("Workflow");
        for (id, caption, y, choices) in [
            (
                KEEP_AWAKE,
                "Prevent sleep while running",
                76,
                &["Off", "On"][..],
            ),
            (
                DIFF_MARKERS,
                "Diff markers",
                114,
                &["Plus and minus", "Color only"][..],
            ),
            (
                CONTEXT_USAGE,
                "Show context window usage",
                152,
                &["Off", "On"][..],
            ),
        ] {
            label(caption, 216, y, 198);
            dropdown(id, 419, y, 255, choices);
        }

        label("Follow-up behavior", 216, 190, 198);
        dropdown(
            FOLLOW_UP,
            419,
            190,
            255,
            &["Queue for next turn", "Steer current turn"],
        );
        group.set(INTERFACE as isize);
        heading("Access & window");
        for (id, caption, y, choices) in [
            (REDUCE_MOTION, "Reduce motion", 76, &["Off", "On"][..]),
            (
                PERMISSION_DEFAULT,
                "Default permissions",
                114,
                &["Use account setting", "Read-only", "Workspace"][..],
            ),
            (
                CLOSE_TO_TRAY,
                "Minimize to tray on close",
                152,
                &["Off", "On"][..],
            ),
        ] {
            label(caption, 216, y, 198);
            dropdown(id, 419, y, 255, choices);
        }

        group.set(NOTIFICATION_SECTION as isize);
        heading("Notifications");
        for (id, caption, y, choices) in [
            (
                NOTIFICATIONS,
                "Turn completion alerts",
                76,
                &theme::CompletionAlerts::OPTIONS[..],
            ),
            (
                PERMISSION_NOTIFICATIONS,
                "Permission notifications",
                114,
                &["Off", "When in the background"][..],
            ),
            (
                NOTIFICATION_SOUND,
                "Notification sound",
                152,
                &theme::NotificationSound::OPTIONS[..],
            ),
        ] {
            label(caption, 216, y, 198);
            dropdown(id, 419, y, 255, choices);
        }

        group.set(APPEARANCE as isize);
        heading("Appearance");
        let wallpaper_heading = make("STATIC", "Wallpaper", SS_CENTERIMAGE | SS_NOPREFIX, 0, 452, 69, 222, 32);
        SendMessageW(wallpaper_heading, WM_SETFONT, heading_font as usize, 0);
        make("STATIC", "Background image", SS_CENTERIMAGE | SS_NOPREFIX, 0, 452, 106, 222, 22);
        make(
            "STATIC",
            "",
            SS_CENTERIMAGE | SS_PATHELLIPSIS | SS_NOPREFIX,
            IMAGE,
            452,
            132,
            222,
            22,
        );
        button("Choose image…", PHOTO, 452, 158, 222);
        button("Remove background", BACKGROUND, 452, 194, 222);
        label("Placement", 452, 231, 81);
        dropdown(PLACEMENT, 537, 231, 137, &theme::PLACEMENTS);
        let cc = INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_BAR_CLASSES,
        };
        InitCommonControlsEx(&cc);
        for (id, value, caption, y) in [
            (TRANSPARENCY, TRANS_VALUE, "Output transparency", 267),
            (BLUR, BLUR_VALUE, "Output blur", 326),
        ] {
            make("STATIC", caption, SS_CENTERIMAGE | SS_NOPREFIX, 0, 452, y, 222, 23);
            let bar = make(
                "msctls_trackbar32",
                "",
                WS_TABSTOP | TBS_NOTICKS,
                id,
                452,
                y + 24,
                149,
                30,
            );
            SendMessageW(bar, TBM_SETRANGE, 1, 100 << 16);
            SendMessageW(bar, TBM_SETPAGESIZE, 0, 10);
            windows_sys::Win32::UI::Shell::SetWindowSubclass(bar, Some(slider_proc), id as usize, 0);
            let edit = make(
                "EDIT",
                "",
                WS_TABSTOP | ES_RIGHT as u32 | ES_AUTOHSCROLL as u32,
                value,
                614,
                y + 26,
                56,
                24,
            );
            SendMessageW(edit, EM_SETLIMITTEXT, 12, 0);
        }
        label("Theme", 216, 76, 56);
        dropdown(PRESET, 278, 76, 156, &theme::PRESETS);
        label("Use pointer cursors", 216, 112, 146);
        dropdown(POINTER_CURSORS, 367, 112, 67, &["Off", "On"]);
        for (i, caption) in LABELS.iter().enumerate() {
            let y = 148 + i as i32 * 36;
            label(caption, 216, y, 80);
            button("", COLORS + i as i32, 304, y, 130);
        }
        make("STATIC", "Scrollbar color", SS_CENTERIMAGE | SS_NOPREFIX, 0, 216, 326, 218, 24);
        button("", SCROLLBAR_COLOR, 216, 353, 148);
        button("Use auto", SCROLLBAR_AUTO, 372, 353, 74);
        button("Import theme…", IMPORT_THEME, 216, 400, 166);
        button("Export theme…", EXPORT_THEME, 392, 400, 166);

        group.set(PERSONALIZATION as isize);
        heading("Personalization");
        button("Edit global AGENTS.md", INSTRUCTIONS, 216, 76, 260);
        button("Edit keyboard shortcuts", EDIT_SHORTCUTS, 216, 122, 260);
        button("Reset keyboard shortcuts", RESET_SHORTCUTS, 216, 168, 260);
        group.set(ACCOUNT as isize);
        heading("Account");
        let plan = PLAN.with(|value| value.borrow().clone());
        let profile = make(
            "STATIC",
            &plan,
            SS_CENTERIMAGE | SS_NOPREFIX,
            ACCOUNT_PROFILE,
            216,
            76,
            458,
            34,
        );
        if !antigravity::requested() {
            if plan.is_empty() {
                set(profile, "ChatGPT is signed out");
            } else {
                set(profile, &format!("Signed in · {plan}"));
            }
            button("Sign in with ChatGPT", CODEX_SETUP, 216, 118, 243);
            button("Manage ChatGPT account ↗", ACCOUNT_SETTINGS, 470, 118, 204);
            make("STATIC", "", SS_NOPREFIX, CODEX_SETUP_STATUS, 216, 155, 458, 37);
            setup_status(h, !plan.is_empty(), "");
            button("View account usage", ACCOUNT_USAGE, 470, 195, 204);
            button("Scheduled tasks…", TASKS, 216, 195, 200);
            button("Archived chats…", archive::BUTTON, 216, 236, 200);
        } else {
            set(profile, "Antigravity account");
            button("View account usage", ACCOUNT_USAGE, 470, 118, 204);
            button("Archived chats…", archive::BUTTON, 216, 118, 200);
        }
        let google_y = if antigravity::requested() { 175 } else { 287 };
        button("Sign in with Google", ANTIGRAVITY_SIGN_IN, 216, google_y, 243);
        button("Get code", ANTIGRAVITY_GET_CODE, 470, google_y, 92);
        button("Enter code", ANTIGRAVITY_ENTER_CODE, 570, google_y, 104);
        make("STATIC", "", SS_NOPREFIX, ANTIGRAVITY_STATUS, 216, google_y + 39, 458, 42);
        poll_antigravity(h);
        group.set(CONNECTIONS as isize);
        heading("Connections");
        label("Enable Antigravity", 216, 73, 150);
        dropdown(ANTIGRAVITY, 370, 73, 88, &["Off", "On"]);
        label("Default harness", 216, 111, 150);
        dropdown(DEFAULT_HARNESS, 370, 111, 126, &theme::Harness::LABELS);
        if !antigravity::requested() {
        make(
            "STATIC",
            "Remote control is off",
            SS_CENTERIMAGE | SS_NOPREFIX,
            remote::STATUS,
            216,
            178,
            458,
            32,
        );
        button("Allow remote access", remote::TOGGLE as i32, 216, 211, 153);
        button("Refresh status", remote::REFRESH as i32, 377, 211, 143);
        button("Pair a device", remote::PAIR as i32, 216, 249, 153);
        button("Paired devices", remote::DEVICES as i32, 377, 249, 143);
        make("STATIC", "", SS_NOPREFIX, remote::DETAIL, 216, 285, 312, 75);
        make("STATIC", "", SS_OWNERDRAW, remote::QR, 536, 212, 138, 146);
        button_at(
            "Control other devices in Codex ↗",
            remote::OTHER as i32,
            216,
            365,
            240,
            30,
        );
        button_at(
            "SSH connections in Codex ↗",
            remote::SSH as i32,
            464,
            365,
            210,
            30,
        );
        button_at(
            "Keep PC awake while hosting: Off",
            remote::KEEP_AWAKE as i32,
            216,
            401,
            300,
            30,
        );
        }
        group.set(USAGE_SECTION as isize);
        heading(if antigravity::requested() { "Antigravity Usage" } else { "Usage" });
        if antigravity::requested() {
            button("Gemini usage limits", ANTIGRAVITY_OPEN_USAGE, 216, 73, 209);
            button("Google AI credits", GOOGLE_AI_CREDITS, 436, 73, 209);
            button("Antigravity quota guide", ANTIGRAVITY_QUOTA_HELP, 216, 164, 209);
            make(
                "STATIC",
                "Google shows Antigravity model quotas in Antigravity Settings > Models or with /usage in the official interactive CLI.",
                SS_NOPREFIX,
                ANTIGRAVITY_USAGE,
                216, 115, 458, 42,
            );
        }
        button("Usage history", usage_page::HISTORY, 216, 73, 130);
        button("OpenAI usage", usage_page::WEB, 352, 73, 130);
        button("Refresh", usage_page::REFRESH, 596, 73, 78);
        let filter = make(
            "EDIT",
            "",
            WS_TABSTOP | ES_AUTOHSCROLL as u32,
            usage_page::FILTER,
            216,
            112,
            148,
            30,
        );
        SendMessageW(
            filter,
            0x1501,
            0,
            wide("Filter by date or name").as_ptr() as isize,
        );
        SendMessageW(filter, EM_SETLIMITTEXT, 100, 0);
        dropdown(usage_page::GROUP, 372, 111, 142, &usage_page::GROUPS);
        dropdown(usage_page::RANGE, 522, 111, 152, &usage_page::RANGES);
        select_choice(h, usage_page::RANGE, 1);
        make(
            "STATIC",
            "Plan limits, credits, and token activity",
            SS_OWNERDRAW,
            usage_page::PANEL,
            216,
            150,
            458,
            226,
        );
        button("Use a RESET", usage_page::REDEEM, 376, 439, 123);
        button("Preview limit warning", usage_page::PREVIEW_LIMIT, 216, 407, 159);
        button("Sign in to ChatGPT", usage_page::SIGN_IN, 453, 73, 137);
        EnableWindow(GetDlgItem(h, usage_page::REDEEM), 0);
        make(
            "STATIC",
            "Account analytics from ChatGPT",
            SS_CENTERIMAGE,
            usage_page::BROWSER,
            216,
            151,
            458,
            224,
        );
        group.set(SEARCH_GROUP as isize);
        heading("Search results");
        let search_results = make(
            "LISTBOX",
            "",
            WS_TABSTOP
                | WS_VSCROLL
                | (LBS_NOTIFY | LBS_HASSTRINGS | LBS_NOINTEGRALHEIGHT | LBS_OWNERDRAWFIXED) as u32,
            SEARCH_RESULTS,
            216,
            74,
            458,
            321,
        );
        windows_sys::Win32::UI::Shell::SetWindowSubclass(
            search_results,
            Some(search_results_proc),
            2298,
            0,
        );
        SendMessageW(search_results, LB_SETITEMHEIGHT, 0, px(33) as isize);
        appearance::install_hover(search_results);
        for (group, target, name) in [
            (MODELS, GENERAL_MODEL, "Default model"),
            (MODELS, GENERAL_EFFORT, "Default thinking strength"),
            (MODELS, EFFORT_LIST, "Show or hide thinking strengths"),
            (APPEARANCE, PRESET, "Theme preset"),
            (WORKFLOW, FOLLOW_UP, "Follow-up behavior"),
            (APPEARANCE, PHOTO, "Wallpaper background image"),
            (APPEARANCE, BACKGROUND, "Remove wallpaper background"),
            (APPEARANCE, PLACEMENT, "Wallpaper placement"),
            (APPEARANCE, BLUR_VALUE, "Wallpaper output blur percentage"),
            (APPEARANCE, TRANS_VALUE, "Wallpaper output transparency percentage"),
            (GENERAL, DEFAULT_WORKSPACE, "Default workspace folder"),
            (GENERAL, DATA_DIRECTORY, "App data folder"),
            (CONNECTIONS, DEFAULT_HARNESS, "Default harness"),
        ] {
            search_index.entries.push(SearchEntry {
                group,
                target,
                title: name.into(),
                row: -100,
            });
        }
        search_index
            .entries
            .dedup_by(|a, b| a.group == b.group && a.title == b.title);
        if SetPropW(
            h,
            wide(SEARCH_INDEX).as_ptr(),
            Box::into_raw(search_index) as isize,
        ) == 0
        {
            drop(Box::from_raw(index));
        }
        SendMessageW(h, DM_SETDEFID, IDOK as usize, 0);
        sync(h, &*(l as *const Settings));
        poll_antigravity(h);
        section(h, GENERAL);
        return 1;
    }
    if m == WM_ERASEBKGND {
        let mut rect: RECT = zeroed();
        GetClientRect(h, &mut rect);
        let scale = GetPropW(h, wide(SCALE_PROPERTY).as_ptr()).max(1) as i32;
        appearance::settings_background(
            w as isize,
            rect,
            197 * scale / 96,
            63 * scale / 96,
            footer_y(h, scale) - 14 * scale / 96,
        );
        return 1;
    }
    if m == WM_CTLCOLORSTATIC {
        let id = GetDlgCtrlID(l);
        return appearance::settings_label(
            w as isize,
            id == 0 && GetWindowLongPtrW(l, GWLP_USERDATA) == 0,
            id == WORKSPACE_NOTE,
        );
    }
    if m == WM_CTLCOLOREDIT && GetDlgCtrlID(l) == SEARCH {
        return appearance::control_color(w as isize, l);
    }
    if matches!(m, WM_CTLCOLORDLG | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX) {
        return appearance::options_color(w as isize);
    }
    if m == WM_MEASUREITEM {
        return chatmenu::measure(h, l) as isize;
    }
    if m == WM_DRAWITEM {
        if chatmenu::draw(l) {
            return 1;
        }
        let item = &*(l as *const DRAWITEMSTRUCT);
        if item.CtlID == usage_page::PANEL as u32 {
            usage_page::draw(item);
            return 1;
        }
        if matches!(item.CtlID as i32, MODEL_LIST | EFFORT_LIST) {
            appearance::draw_model_result(item);
            return 1;
        }
        if item.CtlID == SEARCH_RESULTS as u32 {
            appearance::draw_settings_result(item);
            return 1;
        }
        if item.CtlID == remote::QR as u32 {
            remote::draw_qr(item.hDC, item.rcItem);
            return 1;
        }
        let ptr = GetWindowLongPtrW(h, GWLP_USERDATA) as *const Settings;
        let chip = if ptr.is_null() {
            None
        } else {
            match item.CtlID as i32 {
                SCROLLBAR_COLOR => Some((*ptr).scrollbar_color(false)),
                id if (COLORS..COLORS + 5).contains(&id) => {
                    Some((*ptr).colors[(id - COLORS) as usize])
                }
                _ => None,
            }
        };
        use appearance::SettingsButton;
        let id = item.CtlID as i32;
        let kind = if id == IDOK {
            SettingsButton::Apply {
                saved: GetPropW(h, wide(SHOW_SAVED).as_ptr()) != 0,
            }
        } else if matches!(id, CODEX_SETUP | ANTIGRAVITY_SIGN_IN | usage_page::SIGN_IN) {
            SettingsButton::Primary
        } else if id == IDCANCEL {
            SettingsButton::Back
        } else if SECTIONS.iter().any(|(section, _)| *section == id) {
            SettingsButton::Navigation {
                active: GetPropW(h, wide(SECTION_PROPERTY).as_ptr()) == id as isize,
            }
        } else if matches!(id, DEFAULT_WORKSPACE | DATA_DIRECTORY) {
            SettingsButton::Folder
        } else if !dropdowns(h).is_null() && (*dropdowns(h)).contains_key(&id) {
            SettingsButton::Dropdown
        } else {
            SettingsButton::Action
        };
        appearance::settings_button(item, chip, kind);
        return 1;
    }
    if m == WM_NCDESTROY {
        usage_web::close();
        let account = RemovePropW(h, wide(ANTIGRAVITY_ACCOUNT).as_ptr()) as *mut AntigravityAccount;
        if !account.is_null() {
            drop(Box::from_raw(account));
        }
        RemovePropW(h, wide(SHOW_SAVED).as_ptr());
        let saved = RemovePropW(h, wide(LAST_APPLIED).as_ptr()) as *mut Settings;
        if !saved.is_null() {
            drop(Box::from_raw(saved));
        }
        let index = RemovePropW(h, wide(SEARCH_INDEX).as_ptr()) as *mut SearchIndex;
        if !index.is_null() {
            drop(Box::from_raw(index));
        }
        let lists = RemovePropW(h, wide(CHOICES_PROPERTY).as_ptr()) as *mut Dropdowns;
        if !lists.is_null() {
            drop(Box::from_raw(lists));
        }
        RemovePropW(h, wide(SECTION_PROPERTY).as_ptr());
        RemovePropW(h, wide(SCALE_PROPERTY).as_ptr());
        let heading = RemovePropW(h, wide(HEADING_FONT_PROPERTY).as_ptr());
        if heading != 0 {
            DeleteObject(heading);
        }
        let font = RemovePropW(h, wide(FONT_PROPERTY).as_ptr());
        if font != 0 {
            DeleteObject(font);
        }
        let title_font = RemovePropW(h, wide(TITLE_FONT_PROPERTY).as_ptr());
        if title_font != 0 {
            DeleteObject(title_font);
        }
        let tab_font = RemovePropW(h, wide(TAB_FONT_PROPERTY).as_ptr());
        if tab_font != 0 {
            DeleteObject(tab_font);
        }
        return 0;
    }
    if m == WM_HSCROLL && l != 0 {
        let ptr = GetWindowLongPtrW(h, GWLP_USERDATA) as *mut Settings;
        if ptr.is_null() {
            return 0;
        }
        let value = SendMessageW(l, TBM_GETPOS, 0, 0).clamp(0, 100) as u8;
        let label = match GetDlgCtrlID(l) {
            TRANSPARENCY => {
                (*ptr).transparency = value;
                TRANS_VALUE
            }
            BLUR => {
                (*ptr).blur = value;
                BLUR_VALUE
            }
            _ => return 0,
        };
        set(GetDlgItem(h, label), &format!("{value}%"));
        refresh_apply(h, &*ptr);
        return 1;
    }
    if m == WM_TIMER && w == ANTIGRAVITY_TIMER {
        poll_antigravity(h);
        return 1;
    }
    if m == WM_CLOSE {
        PostMessageW(GetParent(h), CLOSED, 0, 0);
        return 1;
    }
    if m != WM_COMMAND {
        return 0;
    }
    let ptr = GetWindowLongPtrW(h, GWLP_USERDATA) as *mut Settings;
    if ptr.is_null() {
        return 0;
    }
    match (w & 65535) as i32 {
        id if SECTIONS.iter().any(|(section_id, _)| *section_id == id) => navigate(h, id),
        SEARCH if (w >> 16) as u32 == EN_CHANGE => search_settings(h),
        MODEL_LIST if (w >> 16) as u32 == MODEL_ACTIVATED => toggle_model(h, &mut *ptr),
        EFFORT_LIST if (w >> 16) as u32 == MODEL_ACTIVATED => toggle_effort(h, &mut *ptr),
        SEARCH_RESULTS if (w >> 16) as u32 == LBN_DBLCLK => open_search_result(h),
        id if (remote::REFRESH..=remote::KEEP_AWAKE).contains(&(id as usize)) => {
            PostMessageW(GetParent(h), remote::COMMAND, id as usize, 0);
        }
        id if !dropdowns(h).is_null() && (*dropdowns(h)).contains_key(&id) => {
            if let Some(selection) = choose_option(h, id) {
                select_choice(h, id, selection);
                match id {
                    GENERAL_MODEL => {
                        read_selections(h, &mut *ptr);
                        refresh_model_rows(h, &(*ptr).general);
                    }
                    PRESET => {
                        read_general(h, &mut *ptr);
                        (*ptr).apply_preset(selection);
                        sync(h, &*ptr);
                    }
                    PLACEMENT => (*ptr).placement = selection,
                    usage_page::GROUP => {
                        PostMessageW(
                            GetParent(h),
                            usage_page::COMMAND,
                            usage_page::SET_GROUP,
                            selection as isize,
                        );
                    }
                    usage_page::RANGE => {
                        PostMessageW(
                            GetParent(h),
                            usage_page::COMMAND,
                            usage_page::UPDATE,
                            selection as isize,
                        );
                    }

                    _ => {}
                }
            }
        }
        usage_page::FILTER => {
            if (w >> 16) as u32 == EN_CHANGE {
                PostMessageW(GetParent(h), usage_page::COMMAND, usage_page::UPDATE, -1);
            }
        }
        ANTIGRAVITY_SIGN_IN | ANTIGRAVITY_GET_CODE | ANTIGRAVITY_ENTER_CODE => {
            antigravity_command(h, (w & 65535) as i32);
        }
        id @ (ANTIGRAVITY_OPEN_USAGE | GOOGLE_AI_CREDITS | ANTIGRAVITY_QUOTA_HELP) => {
            let url = match id {
                ANTIGRAVITY_OPEN_USAGE => "https://gemini.google.com/usage",
                GOOGLE_AI_CREDITS => "https://one.google.com/ai/credits",
                _ => "https://antigravity.google/docs/cli/commands/usage",
            };
            if let Err(error) = open_antigravity_url(h, url) {
                set(GetDlgItem(h, ANTIGRAVITY_USAGE), &error.to_string());
            }
        }
        usage_page::REFRESH
        | usage_page::PREVIEW_LIMIT
        | usage_page::REDEEM
        | usage_page::WEB
        | usage_page::HISTORY
        | usage_page::SIGN_IN => {
            PostMessageW(GetParent(h), usage_page::COMMAND, w & 65535, 0);
        }
        TRANS_VALUE | BLUR_VALUE => {
            if (w >> 16) as u32 == EN_KILLFOCUS {
                read_percent(h, &mut *ptr, (w & 65535) as i32);
            }
        }
        archive::BUTTON => {
            PostMessageW(GetParent(h), archive::OPEN, h as usize, 0);
        }
        INSTRUCTIONS => {
            if let Err(error) = personal::edit(h) {
                notify_error(h, "Personal instructions", &error.to_string());
            }
        }
        updates::BUTTON => updates::pressed(h),
        RESTART_BUTTON => {
            PostMessageW(GetParent(h), RESTART, 0, 0);
        }
        EDIT_SHORTCUTS => shortcuts::edit(h, &mut (*ptr).client.shortcuts),
        RESET_SHORTCUTS => {
            if form::confirm(
                h,
                "Restore the default keyboard shortcuts? Select Apply to save the change.",
                "Reset",
            ) {
                (*ptr).client.shortcuts = shortcuts::Shortcuts::default();
            }
        }
        IMPORT_THEME | EXPORT_THEME => {
            read_general(h, &mut *ptr);
            let exporting = (w & 65535) as i32 == EXPORT_THEME;
            let title = if exporting {
                "Export theme"
            } else {
                "Import theme"
            };
            match theme_file(h, &mut *ptr, exporting) {
                Ok(true) if !exporting => sync(h, &*ptr),
                Err(error) => notify_error(h, title, &error.to_string()),
                _ => {}
            }
        }
        TASKS => {
            PostMessageW(GetParent(h), vanilla_tasks::OPEN, h as usize, 0);
        }
        CODEX_SETUP => {
            PostMessageW(GetParent(h), account_setup::ACTION, 0, 0);
        }
        ACCOUNT_SETTINGS => {
            PostMessageW(GetParent(h), ACCOUNT_MANAGE, 0, 0);
        }
        ACCOUNT_USAGE => open_account_analytics(h),

        IDCANCEL => {
            PostMessageW(GetParent(h), CLOSED, 0, 0);
        }
        IDOK if GetFocus() == GetDlgItem(h, SEARCH)
            && !text(GetDlgItem(h, SEARCH)).trim().is_empty() =>
        {
            SendDlgItemMessageW(h, SEARCH_RESULTS, LB_SETCURSEL, 0, 0);
            open_search_result(h);
        }
        IDOK if GetFocus() == GetDlgItem(h, SEARCH_RESULTS) => open_search_result(h),
        IDOK if GetFocus() == GetDlgItem(h, MODEL_LIST) => toggle_model(h, &mut *ptr),
        IDOK if GetFocus() == GetDlgItem(h, EFFORT_LIST) => toggle_effort(h, &mut *ptr),
        IDOK => {
            read_general(h, &mut *ptr);
            match (*ptr).commit() {
                Ok(()) => {
                    remember_apply(h, &*ptr);
                    PostMessageW(GetParent(h), APPLIED, 0, 0);
                }
                Err(e) => {
                    form::message(
                        h,
                        &e.to_string(),
                        "Options could not be applied",
                        MB_OK | MB_ICONERROR,
                    );
                }
            }
        }
        BACKGROUND => {
            read_general(h, &mut *ptr);
            (*ptr).background = !(*ptr).background;
            sync(h, &*ptr);
        }
        RESET => {
            if form::confirm(h, "Restore all Codex Lite settings to their defaults? Select Apply to save the changes.", "Reset") {
                reset_draft(h, &mut *ptr);
            }
        }
        id @ (DEFAULT_WORKSPACE | DATA_DIRECTORY) => {
            let workflow = &mut (*ptr).workflow;
            let (current, title) = if id == DEFAULT_WORKSPACE {
                (&mut workflow.workspace, "Default workspace folder")
            } else {
                (&mut workflow.data_dir, "Codex Lite app data folder")
            };
            match workspace::pick(h, current, title) {
                Ok(Some(path)) => {
                    set(GetDlgItem(h, id), &path);
                    *current = path;
                }
                Ok(None) => {}
                Err(error) => {
                    form::message(
                        h,
                        &error.to_string(),
                        title,
                        MB_OK | MB_ICONERROR,
                    );
                }
            }
        }
        PHOTO => match workspace::pick_images(h, &(*ptr).image) {
            Ok(Some(path)) => {
                (*ptr).image = path;
                read_general(h, &mut *ptr);
                (*ptr).background = true;
                sync(h, &*ptr);
            }
            Ok(None) => {}
            Err(error) => {
                form::message(
                    h,
                    &error.to_string(),
                    "Background image",
                    MB_OK | MB_ICONERROR,
                );
            }
        },

        SCROLLBAR_COLOR => {
            let settings = &mut *ptr;
            if let Some(color) = choose_color(h, settings.scrollbar_color(false)) {
                settings.scrollbar_colors[settings.preset] = Some(color);
                sync_scrollbar(h, settings);
            }
        }
        SCROLLBAR_AUTO => {
            let settings = &mut *ptr;
            if settings.scrollbar_colors[settings.preset].is_some()
                && form::confirm(
                    h,
                    "Restore the automatic scrollbar color for this theme?",
                    "Reset",
                )
            {
                settings.scrollbar_colors[settings.preset] = None;
                sync_scrollbar(h, settings);
            }
        }
        id if (COLORS..COLORS + 5).contains(&id) => {
            let i = (id - COLORS) as usize;
            if let Some(color) = choose_color(h, (*ptr).colors[i]) {
                (*ptr).apply_preset(theme::CUSTOM_PRESET);
                select_choice(h, PRESET, theme::CUSTOM_PRESET);
                (*ptr).colors[i] = color;
                set(GetDlgItem(h, id), &swatch(color));
                sync_scrollbar(h, &*ptr);
            }
        }
        _ => return 0,
    }
    refresh_apply(h, &*ptr);
    1
}
unsafe fn notify_error(owner: H, title: &str, error: &str) {
    form::message(
        owner,
        error,
        title,
        MB_OK | MB_ICONWARNING,
    );
}

fn theme_file(
    owner: H,
    settings: &mut Settings,
    exporting: bool,
) -> Result<bool, Box<dyn std::error::Error>> {
    let path = if exporting {
        workspace::save_theme(owner)?
    } else {
        workspace::pick_theme(owner)?
    };
    let Some(path) = path else { return Ok(false) };
    if exporting {
        std::fs::write(&path, serde_json::to_vec_pretty(&settings.export_theme())?)?;
    } else {
        let bytes = personal::read_limited(Path::new(&path), 64 * 1024)?;
        settings.import_theme(&serde_json::from_slice(&bytes)?)?;
    }
    Ok(true)
}

pub unsafe fn show(w: H, account: &str, catalog: &[Model], draft: &mut Settings) -> H {
    PLAN.with(|p| *p.borrow_mut() = account.to_owned());
    set_catalog(catalog);
    rebuild_model_choices(&draft.general);
    let pane = CreateDialogIndirectParamW(
        GetModuleHandleW(std::ptr::null()),
        PANE.as_ptr().cast(),
        w,
        Some(dialog),
        draft as *mut _ as isize,
    );
    if pane != 0 {
        layout(w, pane);
        ShowWindow(pane, SW_SHOW);
        updates::opened(pane);
        SetFocus(GetDlgItem(pane, GENERAL));
    }
    pane
}

pub unsafe fn open_general(pane: H) {
    navigate(pane, GENERAL);
    SetFocus(GetDlgItem(pane, GENERAL));
}

pub unsafe fn open_usage(pane: H) {
    navigate(pane, USAGE_SECTION);
}

pub unsafe fn open_account_analytics(pane: H) {
    open_usage(pane);
    if antigravity::requested() {
        return;
    }
    PostMessageW(
        GetParent(pane),
        usage_page::COMMAND,
        usage_page::OPEN_OFFICIAL,
        0,
    );
}

pub unsafe fn refresh_account(pane: H, plan: &str) {
    set(GetDlgItem(pane, ACCOUNT_PROFILE), &format!("Signed in · {plan}"));
    setup_status(pane, true, "");
}

pub unsafe fn setup_status(pane: H, busy: bool, status: &str) {
    let button = GetDlgItem(pane, CODEX_SETUP);
    if button == 0 {
        return;
    }
    let label = if Server::codex_executable().is_ok() {
        "Sign in with ChatGPT"
    } else {
        "Install Codex CLI and sign in"
    };
    set(button, label);
    EnableWindow(button, (!busy) as i32);
    set(GetDlgItem(pane, CODEX_SETUP_STATUS), status);
}

pub unsafe fn refresh_fonts(pane: H) {
    let (face, size) =
        theme::client(|settings| (settings.ui_face.name(), settings.ui_font_size as i32));
    let scale = GetPropW(pane, wide(SCALE_PROPERTY).as_ptr()).max(1) as i32;
    for (property, pixels, weight) in [
        (FONT_PROPERTY, size, 400),
        (HEADING_FONT_PROPERTY, 21, 600),
        (TITLE_FONT_PROPERTY, 24, 600),
        (TAB_FONT_PROPERTY, size + 2, 400),
    ] {
        let property = wide(property);
        let previous = GetPropW(pane, property.as_ptr());
        if previous == 0 {
            continue;
        }
        let font = app_font(face, pixels * scale / 96, weight);
        if font == 0 {
            continue;
        }
        if SetPropW(pane, property.as_ptr(), font) == 0 {
            DeleteObject(font);
            continue;
        }
        let mut child = GetWindow(pane, GW_CHILD);
        while child != 0 {
            if SendMessageW(child, WM_GETFONT, 0, 0) == previous {
                SendMessageW(child, WM_SETFONT, font as usize, 0);
            }
            child = GetWindow(child, GW_HWNDNEXT);
        }
        DeleteObject(previous);
    }
}

pub unsafe fn layout(w: H, pane: H) {
    let mut rect: RECT = zeroed();
    GetClientRect(w, &mut rect);
    SetWindowPos(
        pane,
        HWND_TOP,
        0,
        0,
        rect.right,
        rect.bottom,
        SWP_NOACTIVATE,
    );
    layout_usage(pane);
}

pub unsafe fn layout_usage(pane: H) {
    let mut rect: RECT = zeroed();
    GetClientRect(pane, &mut rect);
    let scale = GetPropW(pane, wide(SCALE_PROPERTY).as_ptr()).max(1) as i32;
    let px = |v| v * scale / 96;
    let footer = footer_y(pane, scale);
    let left = px(216);
    let width = (rect.right - left - px(24)).min(px(1000)).max(px(418));
    let right = left + width;
    let history = GetWindowLongPtrW(GetDlgItem(pane, usage_page::FILTER), GWL_STYLE)
        & WS_VISIBLE as isize
        != 0;
    let account_view = usage_web::active(GetDlgItem(pane, usage_page::BROWSER));
    let caption_width =
        |id, minimum| (appearance::text_width(GetDlgItem(pane, id)) + px(24)).max(px(minimum));
    let history_width = if account_view {
        0
    } else {
        caption_width(usage_page::HISTORY, 132)
    };
    let account_width = caption_width(usage_page::WEB, 112);
    let side_width = if account_view {
        caption_width(usage_page::SIGN_IN, 123)
    } else {
        0
    };
    let reset_credit_width = caption_width(usage_page::REDEEM, 123);
    let refresh_width = caption_width(usage_page::REFRESH, 77);
    let gap = px(7);
    let wrapped = history_width
        + account_width
        + side_width
        + refresh_width
        + gap * if side_width > 0 { 3 } else { 2 }
        > width;
    let action_y = if wrapped { px(112) } else { px(73) };
    let chart_offset = if wrapped { px(39) } else { 0 };
    let top = (if history { px(152) } else { px(114) }) + chart_offset;
    let action = footer - px(25);
    let place = |id, x, y, w, h| {
        SetWindowPos(
            GetDlgItem(pane, id),
            0,
            x,
            y,
            w,
            h,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    };
    let model_width = (width / 2).max(px(229)).min(width);
    let effort_left = left + model_width + px(10);
    let effort_width = right - effort_left;
    let list_height = (footer - px(MODEL_LIST_TOP + 16)).max(px(90));
    place(MODEL_COUNT, left, px(MODEL_COUNT_TOP), model_width, px(25));
    place(
        MODEL_LIST,
        left,
        px(MODEL_LIST_TOP),
        model_width,
        list_height,
    );
    place(EFFORT_HEADING, effort_left, px(MODEL_COUNT_TOP), effort_width, px(25));
    place(EFFORT_LIST, effort_left, px(MODEL_LIST_TOP), effort_width, list_height);
    place(IDCANCEL, px(12), px(BACK_TOP), px(174), px(32));
    place(IDOK, px(222), footer, px(109), px(32));
    let reset_defaults_x = right - px(130);
    place(RESET, reset_defaults_x, footer, px(130), px(32));
    let reset_credit_x = (px(331) + reset_defaults_x - reset_credit_width) / 2;
    place(
        usage_page::REDEEM,
        reset_credit_x,
        footer,
        reset_credit_width,
        px(32),
    );
    place(usage_page::HISTORY, left, px(73), history_width, px(32));
    let account_x = left + history_width + if history_width > 0 { gap } else { 0 };
    place(
        usage_page::WEB,
        account_x,
        px(73),
        if !account_view && !wrapped {
            (right - refresh_width - gap - account_x).max(account_width)
        } else {
            account_width
        },
        px(32),
    );
    if side_width > 0 {
        place(
            usage_page::SIGN_IN,
            right - refresh_width - gap - side_width,
            action_y,
            side_width,
            px(32),
        );
    }
    place(
        usage_page::REFRESH,
        right - refresh_width,
        action_y,
        refresh_width,
        px(32),
    );
    place(
        usage_page::PANEL,
        left,
        top,
        width,
        (action - top - px(9)).max(px(70)),
    );
    place(
        usage_page::BROWSER,
        left,
        px(114) + chart_offset,
        width,
        (footer - px(150) - chart_offset).max(px(118)),
    );
    place(
        usage_page::PREVIEW_LIMIT,
        left,
        footer - px(32),
        caption_width(usage_page::PREVIEW_LIMIT, 159),
        px(26),
    );
    usage_web::resize(GetDlgItem(pane, usage_page::BROWSER));
    place(
        usage_page::FILTER,
        left + px(150),
        px(111) + chart_offset,
        (width - px(310)).max(px(105)),
        px(32),
    );
    place(
        usage_page::GROUP,
        left,
        px(111) + chart_offset,
        px(142),
        px(32),
    );
    place(
        usage_page::RANGE,
        right - px(152),
        px(111) + chart_offset,
        px(152),
        px(32),
    );
}

unsafe fn footer_y(pane: H, scale: i32) -> i32 {
    let mut rect: RECT = zeroed();
    GetClientRect(pane, &mut rect);
    (rect.bottom - 46 * scale / 96).max(439 * scale / 96)
}

const PANE: [u32; 6] = [
    WS_CHILD | WS_CLIPSIBLINGS | DS_CONTROL as u32,
    WS_EX_CONTROLPARENT,
    0,
    0,
    0,
    0,
];
pub const TEMPLATE: [u32; 6] = [
    WS_POPUP | WS_SYSMENU | WS_CLIPCHILDREN,
    0,
    0,
    275 << 16,
    211,
    0,
];
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wallpaper_sliders_match_appearance_after_dark_and_light_switches() {
        unsafe {
            let mut draft = Settings::default();
            let pane = CreateDialogIndirectParamW(
                GetModuleHandleW(std::ptr::null()), TEMPLATE.as_ptr().cast(), 0,
                Some(dialog), &mut draft as *mut _ as isize,
            );
            assert_ne!(pane, 0);
            let screen = GetDC(0);
            let dc = CreateCompatibleDC(screen);
            let bmp = CreateCompatibleBitmap(screen, 360, 80);
            let old = SelectObject(dc, bmp);
            let original = theme::current();
            let mut colors = Vec::new();
            for preset in [0, theme::LIGHT_PRESET, 0] {
                draft.apply_preset(preset);
                theme::test_palette(draft.clone());
                section(pane, GENERAL);
                navigate(pane, APPEARANCE);
                let color = theme::color(appearance::COMPOSER);
                for id in [TRANSPARENCY, BLUR] {
                    let slider = GetDlgItem(pane, id);
                    SendMessageW(slider, WM_PRINTCLIENT, dc as usize, PRF_CLIENT as isize);
                    assert_eq!(GetPixel(dc, 0, 0), color);
                }
                colors.push(color);
            }
            assert_ne!(colors[0], colors[1]);
            assert_eq!(colors[0], colors[2]);
            theme::test_palette(original);
            SelectObject(dc, old);
            DeleteObject(bmp);
            DeleteDC(dc);
            ReleaseDC(0, screen);
            DestroyWindow(pane);
        }
    }

    #[test]
    fn options_dialog_initializes_and_reset_restores_defaults() {
        unsafe {
            let mut draft = Settings::default();
            draft.apply_preset(theme::CUSTOM_PRESET);
            draft.background = true;
            draft.colors[0] = 0xffffff;
            draft.image = "custom.png".into();
            draft.startup = 2;
            set_catalog(&[]);
            let h = CreateDialogIndirectParamW(
                GetModuleHandleW(std::ptr::null()),
                TEMPLATE.as_ptr().cast(),
                0,
                Some(dialog),
                &mut draft as *mut _ as isize,
            );
            assert_ne!(
                h,
                0,
                "Native Options dialog creation failed: {}",
                GetLastError()
            );
            assert_eq!(GetPropW(h, wide(SECTION_PROPERTY).as_ptr()), GENERAL as isize);
            MoveWindow(h, 0, 0, 735, 540, 0);
            for id in [CODEX_SETUP, ANTIGRAVITY_SIGN_IN, ANTIGRAVITY_GET_CODE, ANTIGRAVITY_ENTER_CODE] {
                let button = GetDlgItem(h, id);
                assert_ne!(button, 0);
                assert_eq!(GetWindowLongPtrW(button, GWLP_USERDATA), ACCOUNT as isize);
            }
            setup_status(h, true, "Connecting your account…");
            assert_eq!(text(GetDlgItem(h, CODEX_SETUP_STATUS)), "Connecting your account…");
            refresh_account(h, "ChatGPT · pro");
            assert_eq!(text(GetDlgItem(h, ACCOUNT_PROFILE)), "Signed in · ChatGPT · pro");
            let mut client: RECT = zeroed();
            GetClientRect(h, &mut client);
            for (section_id, _) in SECTIONS {
                section(h, section_id);
                let mut children: Vec<RECT> = Vec::new();
                let mut child = GetWindow(h, GW_CHILD);
                while child != 0 {
                    if GetWindowLongPtrW(child, GWL_STYLE) & WS_VISIBLE as isize != 0 {
                        let mut rect: RECT = zeroed();
                        GetWindowRect(child, &mut rect);
                        MapWindowPoints(0, h, (&mut rect as *mut RECT).cast(), 2);
                        assert!(rect.left >= 0 && rect.top >= 0);
                        assert!(rect.right <= client.right && rect.bottom <= client.bottom);
                        for other in &children {
                            assert!(
                                rect.right <= other.left
                                    || rect.left >= other.right
                                    || rect.bottom <= other.top
                                    || rect.top >= other.bottom,
                                "Control {} overlaps another control in section {section_id}",
                                GetDlgCtrlID(child)
                            );
                        }
                        children.push(rect);
                    }
                    child = GetWindow(child, GW_HWNDNEXT);
                }
            }
            let mut column = None;
            let mut bottom = i32::MIN;
            assert_eq!(text(GetDlgItem(h, IDCANCEL)), "Back");
            layout_usage(h);
            let scale = GetPropW(h, wide(SCALE_PROPERTY).as_ptr()) as i32;
            let detail = GetDlgItem(h, remote::DETAIL);
            let mut detail_area: RECT = zeroed();
            GetClientRect(detail, &mut detail_area);
            let mut measured = detail_area;
            let dc = GetDC(detail);
            let font = app_font(UI_FONT, 18 * scale / 96, 400);
            let previous = SelectObject(dc, font);
            DrawTextW(
                dc,
                wide(remote::PAIRING_CONFLICT_HELP).as_ptr(),
                -1,
                &mut measured,
                DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX,
            );
            SelectObject(dc, previous);
            DeleteObject(font);
            ReleaseDC(detail, dc);
            assert!(measured.bottom > 0 && measured.bottom <= detail_area.bottom);
            let mut back: RECT = zeroed();
            GetWindowRect(GetDlgItem(h, IDCANCEL), &mut back);
            MapWindowPoints(0, h, (&mut back as *mut RECT).cast(), 2);
            assert_eq!(
                (back.left, back.top),
                (12 * scale / 96, BACK_TOP * scale / 96)
            );
            for id in [GENERAL_MODEL, GENERAL_EFFORT, EFFORT_LIST] {
                assert_eq!(
                    GetWindowLongPtrW(GetDlgItem(h, id), GWLP_USERDATA),
                    MODELS as isize
                );
            }
            let default_effort = draft.general.effort.clone();
            let effort_list = GetDlgItem(h, EFFORT_LIST);
            SendMessageW(effort_list, LB_SETCURSEL, 0, 0);
            let toggle = EFFORT_LIST as usize | ((MODEL_ACTIVATED as usize) << 16);
            SendMessageW(h, WM_COMMAND, toggle, 0);
            assert!(draft.general.hidden_efforts.contains("ultra"));
            assert_eq!(draft.general.effort, default_effort);
            SendMessageW(h, WM_COMMAND, toggle, 0);
            assert!(draft.general.hidden_efforts.is_empty());
            section(h, APPEARANCE);
            open_general(h);
            assert_eq!(GetPropW(h, wide(SECTION_PROPERTY).as_ptr()), GENERAL as isize);
            for id in [PHOTO, BACKGROUND, PLACEMENT, TRANSPARENCY, BLUR] {
                assert_eq!(
                    GetWindowLongPtrW(GetDlgItem(h, id), GWLP_USERDATA),
                    APPEARANCE as isize
                );
            }
            for id in [
                CONTENT_FACE,
                CONTENT_SIZE,
                UI_FACE,
                UI_SIZE,
                CODE_SIZE,
                USAGE_AUTO,
                MODE,
                DEFAULT_WORKSPACE,
                DATA_DIRECTORY,
                updates::BUTTON,
                RESTART_BUTTON,
            ] {
                let mut rect: RECT = zeroed();
                GetWindowRect(GetDlgItem(h, id), &mut rect);
                assert!(rect.top >= bottom);
                assert_eq!(
                    *column.get_or_insert((rect.left, rect.right)),
                    (rect.left, rect.right)
                );
                bottom = rect.bottom;
            }
            for id in [CONTENT_SIZE, CODE_SIZE] {
                select_choice(h, id, 16);
                assert_eq!(text(GetDlgItem(h, id)), "26 px");
                let mut rect: RECT = zeroed();
                GetWindowRect(GetDlgItem(h, id), &mut rect);
                assert!(appearance::text_width(GetDlgItem(h, id)) + 39 < rect.right - rect.left);
            }
            let mut note: RECT = zeroed();
            let mut update: RECT = zeroed();
            GetWindowRect(GetDlgItem(h, WORKSPACE_NOTE), &mut note);
            GetWindowRect(GetDlgItem(h, updates::BUTTON), &mut update);
            assert!(update.top - note.bottom >= 8);
            assert_eq!(
                GetWindowLongPtrW(GetDlgItem(h, UI_SIZE), GWLP_USERDATA),
                GENERAL as isize
            );
            select_choice(h, UI_SIZE, 6);
            assert_eq!(text(GetDlgItem(h, UI_SIZE)), "18 px");
            assert_eq!(text(GetDlgItem(h, IMAGE)), "custom.png");
            assert_eq!((*dropdowns(h)).get(&PLACEMENT).unwrap().labels.len(), 5);
            select_choice(h, PLACEMENT, 4);
            assert_eq!(text(GetDlgItem(h, PLACEMENT)), theme::PLACEMENTS[4]);
            assert_eq!(
                text(GetDlgItem(h, DEFAULT_WORKSPACE)),
                draft.workflow.workspace
            );
            assert_eq!(current_choice(h, MODE), 2);
            assert_eq!(SendDlgItemMessageW(h, TRANSPARENCY, TBM_GETPOS, 0, 0), 20);
            for (id, value) in [(TRANSPARENCY, 75), (BLUR, 85)] {
                let bar = GetDlgItem(h, id);
                assert_ne!(bar, 0);
                SendMessageW(bar, TBM_SETPOS, 1, value);
                SendMessageW(h, WM_HSCROLL, 0, bar);
            }
            assert_eq!((draft.transparency, draft.blur), (75, 85));
            set(GetDlgItem(h, TRANS_VALUE), "24");
            set(GetDlgItem(h, BLUR_VALUE), "104%");
            read_general(h, &mut draft);
            assert_eq!((draft.transparency, draft.blur), (24, 100));
            assert_eq!(text(GetDlgItem(h, TRANS_VALUE)), "24%");
            assert_eq!(SendDlgItemMessageW(h, BLUR, TBM_GETPOS, 0, 0), 100);
            for id in [CONTENT_FACE, UI_FACE] {
                assert_eq!(
                    (*dropdowns(h)).get(&id).unwrap().labels,
                    theme::FontFamily::NAMES
                );
            }
            select_choice(h, CONTENT_FACE, 7);
            select_choice(h, UI_FACE, 1);
            read_general(h, &mut draft);
            assert_eq!(draft.general.content_face.name(), "Times New Roman");
            assert_eq!(draft.client.ui_face.name(), "Arial");
            assert_eq!(draft.client.ui_font_size, 18);
            select_choice(h, DEFAULT_HARNESS, 1);
            read_selections(h, &mut draft);
            assert_eq!(draft.client.default_harness, theme::Harness::Antigravity);
            assert!(matches!(text(GetDlgItem(h, ANTIGRAVITY_SIGN_IN)).as_str(),
                "Sign in with Google" | "Install Antigravity CLI and sign in"));

            SendMessageW(h, WM_COMMAND, BACKGROUND as usize, 0);
            assert!(!draft.background);
            reset_draft(h, &mut draft);
            assert_eq!(draft, Settings::default());
            assert_eq!(text(GetDlgItem(h, TRANS_VALUE)), "20%");
            assert_eq!(text(GetDlgItem(h, BLUR_VALUE)), "20%");
            assert_eq!(current_choice(h, MODE), 0);
            assert_eq!(text(GetDlgItem(h, IMAGE)), "No background");
            assert_eq!(current_choice(h, PRESET), 0);
            assert_eq!(text(GetDlgItem(h, CONTENT_FACE)), UI_FONT);
            assert_eq!(text(GetDlgItem(h, UI_FACE)), UI_FONT);
            DestroyWindow(h);
        }
    }
}
