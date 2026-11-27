use super::*;
use std::{
    cell::{Cell, RefCell},
    sync::{mpsc, OnceLock},
    time::{Duration, Instant},
};
use windows_sys::Win32::UI::Shell::*;

pub const MESSAGE: u32 = WM_APP + 22;
pub const TRAY_MESSAGE: u32 = WM_APP + 23;
pub const QUIT: u32 = WM_APP + 24;
pub const EXPIRY_TIMER: usize = 0x4e43;
const PERMISSION_ICON: u32 = 1;
const TRAY_ICON: u32 = 2;
const FIRST_COMPLETION_ICON: u32 = 3;
thread_local! {
    static TRAY_OWNER: Cell<H> = const { Cell::new(0) };
    static NEXT_COMPLETION_ICON: Cell<u32> = const { Cell::new(FIRST_COMPLETION_ICON) };
    static COMPLETION_ICONS: RefCell<HashMap<u32, Instant>> = RefCell::new(HashMap::new());
}

#[cfg(test)]
thread_local! {
    pub(super) static COMPLETION_ALERTS_SENT: Cell<usize> = const { Cell::new(0) };
}

pub unsafe fn taskbar_created() -> u32 {
    static REGISTERED: OnceLock<u32> = OnceLock::new();
    *REGISTERED.get_or_init(|| RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()))
}

unsafe fn add_tray_icon(w: H) -> bool {
    let mut data = icon_data(w, TRAY_ICON);
    data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    data.uCallbackMessage = TRAY_MESSAGE;
    data.hIcon = app_icon_at(GetSystemMetrics(SM_CXSMICON));
    let tip = wide("Codex Lite");
    data.szTip[..tip.len()].copy_from_slice(&tip);
    Shell_NotifyIconW(NIM_ADD, &data) != 0 || Shell_NotifyIconW(NIM_MODIFY, &data) != 0
}

pub unsafe fn sync_tray_icon(w: H, enabled: bool) -> bool {
    if !enabled {
        clear_tray(w);
        return false;
    }
    if TRAY_OWNER.get() == w || add_tray_icon(w) {
        TRAY_OWNER.set(w);
        true
    } else {
        false
    }
}

pub unsafe fn hide_to_tray(w: H) {
    if sync_tray_icon(w, true) {
        ShowWindow(w, SW_HIDE);
    } else {
        ShowWindow(w, SW_MINIMIZE);
    }
}

pub unsafe fn restore_tray_icon(w: H) {
    if TRAY_OWNER.get() == w && !add_tray_icon(w) {
        TRAY_OWNER.set(0);
        if IsWindowVisible(w) == 0 {
            restore(w);
        }
    }
}

pub(super) unsafe fn restore(w: H) {
    ShowWindow(
        w,
        if IsIconic(w) != 0 {
            SW_RESTORE
        } else {
            SW_SHOW
        },
    );
    SetForegroundWindow(w);
}

pub unsafe fn clear_tray(w: H) {
    if TRAY_OWNER.get() == w {
        TRAY_OWNER.set(0);
        let data = icon_data(w, TRAY_ICON);
        Shell_NotifyIconW(NIM_DELETE, &data);
    }
}

pub unsafe fn tray_event(w: H, message: u32) {
    if TRAY_OWNER.get() != w {
        return;
    }
    match message {
        WM_LBUTTONUP | WM_LBUTTONDBLCLK => restore(w),
        WM_RBUTTONUP => {
            let mut point: POINT = zeroed();
            GetCursorPos(&mut point);
            SetForegroundWindow(w);
            let action = chatmenu::popup_at(w, point, TPM_BOTTOMALIGN, 0, |menu| {
                chatmenu::add_row(menu, 1, "Open Codex Lite", "↗", false, 0);
                chatmenu::add_row(menu, 2, "Quit Codex Lite", "×", false, 0);
            });
            PostMessageW(w, WM_NULL, 0, 0);
            match action {
                1 => restore(w),
                2 => {
                    PostMessageW(w, QUIT, 0, 0);
                }
                _ => {}
            }
        }
        _ => {}
    }
}
fn icon_data(w: H, id: u32) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: w,
        uID: id,
        ..unsafe { zeroed() }
    }
}

pub unsafe fn completed(w: H) {
    let (alerts, sound) = theme::completion_preferences();
    let Some(sound) = completion_feedback(focused(w), alerts, sound) else {
        return;
    };
    #[cfg(test)]
    COMPLETION_ALERTS_SENT.set(COMPLETION_ALERTS_SENT.get() + 1);
    if cfg!(test) {
        return;
    }
    match sound {
        theme::NotificationSound::Codex => play_codex_sound(),
        theme::NotificationSound::Windows => {
            MessageBeep(MB_OK);
        }
        theme::NotificationSound::Silent => {}
    }
    let id = NEXT_COMPLETION_ICON.get();
    NEXT_COMPLETION_ICON.set(id.checked_add(1).unwrap_or(FIRST_COMPLETION_ICON));
    if show(w, id, "Your response is ready.", false) {
        COMPLETION_ICONS.with(|icons| {
            let mut icons = icons.borrow_mut();
            if icons.is_empty() {
                SetTimer(w, EXPIRY_TIMER, 30_000, None);
            }
            icons.insert(id, Instant::now());
        });
    }
}

fn completion_feedback(
    focused: bool,
    alerts: theme::CompletionAlerts,
    sound: theme::NotificationSound,
) -> Option<theme::NotificationSound> {
    let enabled = match alerts {
        theme::CompletionAlerts::Off => false,
        theme::CompletionAlerts::Background => !focused,
        theme::CompletionAlerts::Always => true,
    };
    enabled.then_some(sound)
}

pub(super) unsafe fn focused(w: H) -> bool {
    IsWindowVisible(w) != 0
        && IsIconic(w) == 0
        && GetAncestor(GetForegroundWindow(), GA_ROOTOWNER) == w
}

pub unsafe fn permission(w: H) {
    if !focused(w) {
        let windows_sound = theme::client(|settings| settings.notification_sound)
            == theme::NotificationSound::Windows;
        show(
            w,
            PERMISSION_ICON,
            "A Codex chat is waiting for permission.",
            windows_sound,
        );
    }
}

unsafe fn show(w: H, id: u32, message: &str, windows_sound: bool) -> bool {
    let mut data = icon_data(w, id);
    data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    data.uCallbackMessage = MESSAGE;
    data.hIcon = app_icon_at(GetSystemMetrics(SM_CXSMICON));
    let title = wide("Codex Lite");
    data.szTip[..title.len()].copy_from_slice(&title);
    Shell_NotifyIconW(NIM_ADD, &data);

    data.uFlags = NIF_INFO;
    data.dwInfoFlags = NIIF_INFO | NIIF_RESPECT_QUIET_TIME;
    data.szInfoTitle[..title.len()].copy_from_slice(&title);
    if !windows_sound {
        data.dwInfoFlags |= NIIF_NOSOUND;
    }
    let message = wide(message);
    data.szInfo[..message.len()].copy_from_slice(&message);
    let posted = Shell_NotifyIconW(NIM_MODIFY, &data) != 0;
    if !posted {
        Shell_NotifyIconW(NIM_DELETE, &icon_data(w, id));
    }
    posted
}

#[link(name = "winmm")]
extern "system" {
    fn PlaySoundW(sound: *const u8, module: isize, flags: u32) -> i32;
}

#[link(name = "user32")]
extern "system" {
    fn MessageBeep(kind: u32) -> i32;
}

fn play_codex_sound() {
    static PLAYER: OnceLock<Option<mpsc::Sender<()>>> = OnceLock::new();
    let player = PLAYER.get_or_init(|| {
        let (send, pending) = mpsc::channel();
        std::thread::Builder::new()
            .name("codex-notification-sound".into())
            .spawn(move || {
                const SND_MEMORY: u32 = 0x0004;
                const SND_NODEFAULT: u32 = 0x0002;
                static SOUND: &[u8] = include_bytes!("../assets/codex-notification.wav");
                for () in pending {
                    // Let each chime finish without blocking the window thread.
                    unsafe {
                        if PlaySoundW(SOUND.as_ptr(), 0, SND_MEMORY | SND_NODEFAULT) == 0 {
                            MessageBeep(MB_OK);
                        }
                    }
                }
            })
            .ok()
            .map(|_| send)
    });
    if !player
        .as_ref()
        .is_some_and(|player| player.send(()).is_ok())
    {
        unsafe { MessageBeep(MB_OK) };
    }
}

pub unsafe fn event(w: H, id: u32, message: u32) {
    if id != PERMISSION_ICON && !COMPLETION_ICONS.with(|icons| icons.borrow().contains_key(&id)) {
        return;
    }
    if id == PERMISSION_ICON
        && message == NIN_BALLOONSHOW
        && theme::client(|settings| settings.notification_sound) == theme::NotificationSound::Codex
    {
        play_codex_sound();
    }
    if message == NIN_BALLOONUSERCLICK {
        restore(w);
    }
    if matches!(
        message,
        NIN_BALLOONUSERCLICK | NIN_BALLOONTIMEOUT | NIN_BALLOONHIDE
    ) {
        COMPLETION_ICONS.with(|icons| {
            let mut icons = icons.borrow_mut();
            icons.remove(&id);
            if icons.is_empty() {
                KillTimer(w, EXPIRY_TIMER);
            }
        });
        Shell_NotifyIconW(NIM_DELETE, &icon_data(w, id));
    }
}

pub unsafe fn clear(w: H) {
    KillTimer(w, EXPIRY_TIMER);
    Shell_NotifyIconW(NIM_DELETE, &icon_data(w, PERMISSION_ICON));
    for id in COMPLETION_ICONS.with(|icons| icons.take()).into_keys() {
        Shell_NotifyIconW(NIM_DELETE, &icon_data(w, id));
    }
}

pub unsafe fn expire(w: H) {
    let expired = COMPLETION_ICONS.with(|icons| {
        let mut expired = Vec::new();
        let mut icons = icons.borrow_mut();
        icons.retain(|&id, posted| {
            if posted.elapsed() < Duration::from_secs(120) {
                return true;
            }
            expired.push(id);
            false
        });
        if icons.is_empty() {
            KillTimer(w, EXPIRY_TIMER);
        }
        expired
    });
    for id in expired {
        Shell_NotifyIconW(NIM_DELETE, &icon_data(w, id));
    }
}

#[cfg(test)]
#[test]
fn completion_modes_gate_banners_and_every_sound_choice() {
    use theme::{CompletionAlerts as Alerts, NotificationSound as Sound};
    for sound in [Sound::Codex, Sound::Windows, Sound::Silent] {
        for focused in [true, false] {
            assert_eq!(completion_feedback(focused, Alerts::Off, sound), None);
            assert_eq!(completion_feedback(focused, Alerts::Always, sound), Some(sound));
            assert_eq!(
                completion_feedback(focused, Alerts::Background, sound),
                (!focused).then_some(sound)
            );
        }
    }
}
