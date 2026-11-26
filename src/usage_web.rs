use super::*;
use std::cell::Cell;
use webview2_com::{
    CoTaskMemPWSTR, CreateCoreWebView2ControllerCompletedHandler,
    CreateCoreWebView2EnvironmentCompletedHandler, DownloadStartingEventHandler,
    ExecuteScriptCompletedHandler, Microsoft::Web::WebView2::Win32::*,
    NavigationCompletedEventHandler, NavigationStartingEventHandler,
    NewWindowRequestedEventHandler, PermissionRequestedEventHandler,
};
use windows::{
    core::{Interface, HSTRING, PCWSTR, PWSTR},
    Win32::{
        Foundation::{HWND as ComWindow, RECT as ComRect},
        System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED},
    },
};

const ACCOUNT_USAGE: &str = "https://chatgpt.com/settings/usage";
const SIGN_IN: &str = "https://chatgpt.com/auth/login";
pub const CHECK_VIEW: usize = 0x5356;

struct Browser {
    host: H,
    generation: u64,
    controller: Option<ICoreWebView2Controller>,
    destination: &'static str,
    checks_left: u8,
    signed_in: bool,
}

thread_local! {
    static BROWSER: RefCell<Option<Browser>> = const { RefCell::new(None) };
    static NEXT_GENERATION: Cell<u64> = const { Cell::new(0) };
    static COM_READY: Cell<bool> = const { Cell::new(false) };
}

pub fn active(host: H) -> bool {
    host != 0
        && BROWSER.with(|value| {
            value
                .borrow()
                .as_ref()
                .is_some_and(|view| view.host == host)
        })
}

pub fn signed_in(host: H) -> bool {
    host != 0
        && BROWSER.with(|slot| {
            slot.borrow()
                .as_ref()
                .is_some_and(|view| view.host == host && view.signed_in)
        })
}

unsafe fn update_sign_in(host: H, generation: u64, signed_in: bool) {
    let changed = BROWSER.with(|slot| {
        let mut slot = slot.borrow_mut();
        let Some(session) = slot
            .as_mut()
            .filter(|view| view.host == host && view.generation == generation)
        else {
            return false;
        };
        if session.signed_in == signed_in {
            return false;
        }
        session.signed_in = signed_in;
        true
    });
    if changed {
        let pane = GetParent(host);
        usage_page::refresh_sign_in(pane);
        options::layout_usage(pane);
    }
}

fn owns(host: H, generation: u64) -> bool {
    BROWSER.with(|value| {
        value
            .borrow()
            .as_ref()
            .is_some_and(|view| view.host == host && view.generation == generation)
    })
}

pub unsafe fn close() {
    let session = BROWSER.with(|value| value.borrow_mut().take());
    if let Some(session) = session {
        KillTimer(GetAncestor(session.host, GA_ROOT), CHECK_VIEW);
        if let Some(controller) = session.controller {
            let _ = controller.Close();
        }
    }
}

pub unsafe fn resize(host: H) {
    let controller = BROWSER.with(|value| {
        let state = value.borrow();
        state
            .as_ref()
            .filter(|view| view.host == host)?
            .controller
            .clone()
    });
    if let Some(controller) = controller {
        let mut region: RECT = zeroed();
        GetClientRect(host, &mut region);
        let _ = controller.SetBounds(ComRect {
            left: 0,
            top: 0,
            right: region.right,
            bottom: region.bottom,
        });
    }
}

fn trusted_navigation(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let host = rest[..end].to_ascii_lowercase();
    matches!(
        host.as_str(),
        "chatgpt.com"
            | "www.chatgpt.com"
            | "auth.openai.com"
            | "auth0.openai.com"
            | "accounts.google.com"
            | "appleid.apple.com"
            | "login.microsoftonline.com"
            | "login.live.com"
    )
}

pub(super) unsafe fn event_url(
    get: impl FnOnce(*mut PWSTR) -> windows::core::Result<()>,
) -> windows::core::Result<String> {
    let mut uri = PWSTR::null();
    get(&mut uri)?;
    Ok(CoTaskMemPWSTR::from(uri).to_string())
}

unsafe fn configure(
    host: H,
    generation: u64,
    controller: &ICoreWebView2Controller,
) -> windows::core::Result<()> {
    let web = controller.CoreWebView2()?;
    let preferences = web.Settings()?;
    preferences.SetAreHostObjectsAllowed(false)?;
    preferences.SetIsWebMessageEnabled(false)?;
    preferences.SetAreDevToolsEnabled(false)?;
    let mut token = 0;
    web.add_NavigationStarting(
        &NavigationStartingEventHandler::create(Box::new(|_, event| {
            if let Some(event) = event {
                let url = event_url(|out| event.Uri(out)).unwrap_or_default();
                if !trusted_navigation(&url) {
                    event.SetCancel(true)?;
                }
            }
            Ok(())
        })),
        &mut token,
    )?;
    web.add_NewWindowRequested(
        &NewWindowRequestedEventHandler::create(Box::new(|view, event| {
            if let Some(event) = event {
                event.SetHandled(true)?;
                let url = event_url(|out| event.Uri(out)).unwrap_or_default();
                if let Some(view) = view.filter(|_| trusted_navigation(&url)) {
                    view.Navigate(&HSTRING::from(url))?;
                }
            }
            Ok(())
        })),
        &mut token,
    )?;
    web.add_PermissionRequested(
        &PermissionRequestedEventHandler::create(Box::new(|_, event| {
            if let Some(event) = event {
                event.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)?;
            }
            Ok(())
        })),
        &mut token,
    )?;
    if let Ok(view) = web.cast::<ICoreWebView2_4>() {
        view.add_DownloadStarting(
            &DownloadStartingEventHandler::create(Box::new(|_, event| {
                if let Some(event) = event {
                    event.SetCancel(true)?;
                }
                Ok(())
            })),
            &mut token,
        )?;
    }
    web.add_NavigationCompleted(
        &NavigationCompletedEventHandler::create(Box::new(move |_, event| {
            if let Some(event) = event {
                let mut succeeded = windows::core::BOOL(0);
                event.IsSuccess(&mut succeeded)?;
                if owns(host, generation) && IsWindow(host) != 0 && succeeded.as_bool() {
                    set(host, "Account analytics · ChatGPT");
                    BROWSER.with(|slot| {
                        if let Some(session) = slot.borrow_mut().as_mut() {
                            session.checks_left = 12;
                        }
                    });
                    SetTimer(GetAncestor(host, GA_ROOT), CHECK_VIEW, 700, None);
                }
            }
            Ok(())
        })),
        &mut token,
    )?;

    let mut region: RECT = zeroed();
    GetClientRect(host, &mut region);
    controller.SetBounds(ComRect {
        left: 0,
        top: 0,
        right: region.right,
        bottom: region.bottom,
    })?;
    controller.SetIsVisible(true)?;
    let destination = BROWSER.with(|value| {
        value
            .borrow()
            .as_ref()
            .map_or(ACCOUNT_USAGE, |view| view.destination)
    });
    web.Navigate(&HSTRING::from(destination))?;
    Ok(())
}

pub unsafe fn open(host: H) {
    if host == 0 || active(host) {
        return;
    }
    let generation = NEXT_GENERATION.get().wrapping_add(1);
    NEXT_GENERATION.set(generation);
    BROWSER.with(|value| {
        *value.borrow_mut() = Some(Browser {
            host,
            generation,
            controller: None,
            destination: ACCOUNT_USAGE,
            checks_left: 12,
            signed_in: false,
        });
    });
    if !COM_READY.get() {
        if CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_err() {
            set(host, "Windows could not start the account analytics view.");
            return;
        }
        COM_READY.set(true);
    }
    let Ok(profile) = paths::data_dir().map(|dir| dir.join("Account Analytics Profile")) else {
        set(
            host,
            "Could not locate the account analytics profile folder.",
        );
        return;
    };

    set(host, "Opening account analytics from ChatGPT…");
    let ready =
        CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |status, env| {
            if !owns(host, generation) {
                return Ok(());
            }
            let Some(env) = env.filter(|_| status.is_ok()) else {
                set(host, "WebView2 could not start. Select Refresh to retry.");
                return Ok(());
            };
            let controller = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
                move |status, controller| {
                    if let Some(controller) = controller.filter(|_| status.is_ok()) {
                        if !owns(host, generation) {
                            let _ = controller.Close();
                            return Ok(());
                        }
                        if configure(host, generation, &controller).is_ok() {
                            BROWSER.with(|value| {
                                if let Some(session) = value.borrow_mut().as_mut() {
                                    session.controller = Some(controller);
                                }
                            });
                            return Ok(());
                        }
                        let _ = controller.Close();
                    }
                    if owns(host, generation) {
                        set(
                            host,
                            "Could not open account analytics. Select Refresh to retry.",
                        );
                    }
                    Ok(())
                },
            ));
            if env
                .CreateCoreWebView2Controller(ComWindow(host as *mut _), &controller)
                .is_err()
            {
                set(
                    host,
                    "Could not create the account view. Select Refresh to retry.",
                );
            }
            Ok(())
        }));
    if CreateCoreWebView2EnvironmentWithOptions(
        PCWSTR::null(),
        &HSTRING::from(profile.as_os_str()),
        None::<&ICoreWebView2EnvironmentOptions>,
        &ready,
    )
    .is_err()
    {
        set(
            host,
            "Microsoft Edge WebView2 could not open. Select Refresh to retry.",
        );
    }
}

pub unsafe fn check_loaded_view(window: H) {
    let session = BROWSER.with(|slot| {
        let mut slot = slot.borrow_mut();
        let session = slot.as_mut()?;
        if session.checks_left == 0 {
            return None;
        }
        session.checks_left -= 1;
        Some((
            session.host,
            session.generation,
            session.controller.clone()?,
        ))
    });
    let Some((host, generation, controller)) = session else {
        KillTimer(window, CHECK_VIEW);
        return;
    };
    let Ok(web) = controller.CoreWebView2() else {
        return;
    };
    let url = event_url(|out| web.Source(out)).unwrap_or_default();
    if !trusted_navigation(&url) {
        return;
    }
    if !url.starts_with("https://chatgpt.com/") && !url.starts_with("https://www.chatgpt.com/") {
        update_sign_in(host, generation, false);
        return;
    }
    // Read only labels that identify the analytics screen. Account values and
    // sign-in fields never leave the embedded web page.
    const INSPECT_LABELS: &str = r#"(() => {
        const text = document.body?.innerText || '';
        const selectors = [...document.querySelectorAll('button,option,[role="option"],[role="tab"]')];
        const labels = selectors.map(el => el.textContent?.trim() || '');
        if (/just a moment|checking your browser|verify you are human/i.test(text))
            return "verification";
        const usage = /usage history|plan limits|credits history|top chats|tool activity/i.test(text);
        if (usage && (/\bby model\b/i.test(text) || labels.some(label => /^\s*by model\s*$/i.test(label))))
            return "model-filter";
        if (usage) return "usage";
        if (document.querySelector('[data-testid="profile-button"], [data-testid="accounts-menu-button"], button[aria-label="Open profile menu"]'))
            return "signed-in";
        if (location.pathname.includes('/auth/') || /log in|sign in/i.test(text))
            return "sign-in";
        return "loading";
    })()"#;
    let completed = ExecuteScriptCompletedHandler::create(Box::new(move |status, result| {
        if status.is_err() || !owns(host, generation) {
            return Ok(());
        }
        let state = serde_json::from_str::<String>(&result).unwrap_or_default();
        match state.as_str() {
            "model-filter" | "usage" | "signed-in" => update_sign_in(host, generation, true),
            "sign-in" => update_sign_in(host, generation, false),
            _ => {}
        }
        let label = match state.as_str() {
            "model-filter" => "Account Usage History · By model is available",
            "usage" => "Account Usage History loaded",
            "signed-in" => "ChatGPT session signed in",
            "sign-in" => "Account page is asking for ChatGPT sign-in",
            "verification" => "Account page is showing browser verification",
            _ => return Ok(()),
        };
        set(host, label);
        if state == "model-filter" {
            KillTimer(window, CHECK_VIEW);
        }
        Ok(())
    }));
    let _ = web.ExecuteScript(&HSTRING::from(INSPECT_LABELS), &completed);
}

pub unsafe fn sign_in(host: H) {
    if signed_in(host) {
        return;
    }
    let controller = BROWSER.with(|slot| {
        let mut slot = slot.borrow_mut();
        let session = slot.as_mut().filter(|session| session.host == host)?;
        session.destination = SIGN_IN;
        session.controller.clone()
    });
    if let Some(controller) = controller {
        if let Ok(web) = controller.CoreWebView2() {
            let _ = web.Navigate(&HSTRING::from(SIGN_IN));
        }
    }
}

pub unsafe fn refresh(host: H) {
    let view = BROWSER.with(|slot| {
        slot.borrow()
            .as_ref()
            .filter(|session| session.host == host)?
            .controller
            .clone()
    });
    if let Some(view) = view {
        if let Ok(web) = view.CoreWebView2() {
            let _ = web.Navigate(&HSTRING::from(ACCOUNT_USAGE));
        }
    } else {
        close();
        open(host);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn analytics_navigation_is_limited_to_chatgpt_and_sign_in() {
        assert!(trusted_navigation(ACCOUNT_USAGE));
        assert!(trusted_navigation("https://auth.openai.com/log-in"));
        assert!(!trusted_navigation("https://chatgpt.com.example.org/"));
        assert!(!trusted_navigation("https://chatgpt.com@example.org/"));
        assert!(!trusted_navigation("file:///C:/Windows/win.ini"));
    }
}
