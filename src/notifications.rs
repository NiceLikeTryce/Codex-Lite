use super::*;
use std::{
    cell::Cell,
    sync::{mpsc, OnceLock},
};
use windows_sys::Win32::UI::Shell::*;

pub const MESSAGE: u32 = WM_APP + 22;
pub const TRAY_MESSAGE: u32 = WM_APP + 23;
pub const QUIT: u32 = WM_APP + 24;
const PERMISSION_ICON: u32 = 1;
const TRAY_ICON: u32 = 2;
const COMPLETION_ICON: u32 = 3;
thread_local! {
    static TRAY_OWNER: Cell<H> = const { Cell::new(0) };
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
            let font = SendMessageW(GetDlgItem(w, STATUS as i32), WM_GETFONT, 0, 0);
            let action = chatmenu::popup_at(w, point, font, TPM_BOTTOMALIGN, 0, |menu| {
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
    if cfg!(test) {
        return;
    }
    let (sound, show_balloon) = completion_feedback(
        focused(w),
        theme::completion_alerts(),
        theme::client(|settings| settings.notification_sound),
    );
    match sound {
        theme::NotificationSound::Codex => play_codex_sound(),
        theme::NotificationSound::Windows => {
            MessageBeep(MB_OK);
        }
        theme::NotificationSound::Silent => {}
    }
    if show_balloon {
        show(w, COMPLETION_ICON, "Your response is ready.", false);
    }
}

fn completion_feedback(
    focused: bool,
    alerts: theme::CompletionAlerts,
    sound: theme::NotificationSound,
) -> (theme::NotificationSound, bool) {
    let balloon = match alerts {
        theme::CompletionAlerts::Off => false,
        theme::CompletionAlerts::Background => !focused,
        theme::CompletionAlerts::Always => true,
    };
    (
        if focused {
            theme::NotificationSound::Silent
        } else {
            sound
        },
        balloon,
    )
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

unsafe fn show(w: H, id: u32, message: &str, windows_sound: bool) {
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
    if Shell_NotifyIconW(NIM_MODIFY, &data) == 0 {
        Shell_NotifyIconW(NIM_DELETE, &icon_data(w, id));
    }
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
    if !matches!(id, PERMISSION_ICON | COMPLETION_ICON) {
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
        Shell_NotifyIconW(NIM_DELETE, &icon_data(w, id));
    }
}

pub unsafe fn clear(w: H) {
    for id in [PERMISSION_ICON, COMPLETION_ICON] {
        Shell_NotifyIconW(NIM_DELETE, &icon_data(w, id));
    }
}

#[cfg(test)]
#[test]
fn background_completion_sound_is_independent_of_notification_balloons() {
    use theme::{CompletionAlerts as Alerts, NotificationSound as Sound};
    assert_eq!(
        completion_feedback(false, Alerts::Off, Sound::Codex),
        (Sound::Codex, false)
    );
    assert_eq!(
        completion_feedback(true, Alerts::Always, Sound::Codex),
        (Sound::Silent, true)
    );
    assert_eq!(
        completion_feedback(false, Alerts::Background, Sound::Silent),
        (Sound::Silent, true)
    );
}
