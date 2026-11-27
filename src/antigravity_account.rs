use crate::antigravity;
use std::{
    io::{self, BufRead, BufReader, Write},
    os::windows::process::CommandExt,
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver},
    time::{Duration, Instant},
};
use windows_sys::{
    core::PCWSTR,
    Win32::{
        Foundation::{ERROR_NOT_FOUND, HWND},
        Security::Credentials::{CredDeleteW, CredFree, CredReadW, CRED_TYPE_GENERIC},
        UI::WindowsAndMessaging::*,
    },
};

const NO_WINDOW: u32 = 0x08000000;
const NEW_CONSOLE: u32 = 0x00000010;
const CREDENTIAL_TARGET: PCWSTR = windows_sys::w!("gemini:antigravity");
const WINDOW_MARKER: PCWSTR = windows_sys::w!("CodexLiteAntigravity");
pub const DISCONNECT: u32 = WM_APP + 117;

pub enum Usage {
    Quotas(String),
    SignedOut,
    Unavailable(String),
}

impl Usage {
    pub fn message(&self) -> &str {
        match self {
            Self::Quotas(report) | Self::Unavailable(report) => report,
            Self::SignedOut => "Sign in under Connections to see your Antigravity quotas.",
        }
    }
}

fn quota_report(output: &str) -> Option<String> {
    let rows: Vec<_> = output
        .lines()
        .filter_map(|line| {
            let mut columns = line.split('\t').map(str::trim);
            let (group, window, percent, reset) = (
                columns.next()?,
                columns.next()?,
                columns.next()?,
                columns.next()?,
            );
            percent.strip_suffix('%')?.parse::<u8>().ok()?;
            let reset = reset
                .strip_suffix('Z')
                .and_then(|time| time.split_once('T'))
                .filter(|(date, _)| *date != "1970-01-01")
                .map(|(date, clock)| format!("\r\nResets {date} {clock} UTC"))
                .unwrap_or_default();
            Some(format!("{group}\r\n{window}  {percent}{reset}"))
        })
        .collect();
    (!rows.is_empty()).then(|| rows.join("\r\n\r\n"))
}

pub fn check_usage() -> Receiver<Usage> {
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || {
        let result = antigravity::executable().and_then(|exe| {
            Command::new(exe)
                .args(["--print-timeout", "12s", "-p", "/usage"])
                .stdin(Stdio::null())
                .creation_flags(NO_WINDOW)
                .output()
        });
        let usage = match result {
            Ok(output) => {
                let report = String::from_utf8_lossy(&output.stdout);
                let diagnostics = String::from_utf8_lossy(&output.stderr);
                let signed_out = [
                    "authentication required",
                    "not authenticated",
                    "please log in",
                    "please sign in",
                ]
                .iter()
                .any(|message| {
                    diagnostics.to_ascii_lowercase().contains(message)
                        || report.to_ascii_lowercase().contains(message)
                });
                if let Some(report) = output
                    .status
                    .success()
                    .then(|| quota_report(&report))
                    .flatten()
                {
                    Usage::Quotas(report)
                } else if signed_out {
                    Usage::SignedOut
                } else {
                    Usage::Unavailable("Antigravity quotas are unavailable. Try refreshing.".into())
                }
            }
            Err(error) => Usage::Unavailable(error.to_string()),
        };
        let _ = send.send(usage);
    });
    receive
}

pub fn cached_sign_in() -> Option<bool> {
    unsafe {
        let mut entry = std::ptr::null_mut();
        if CredReadW(CREDENTIAL_TARGET, CRED_TYPE_GENERIC, 0, &mut entry) != 0 {
            CredFree(entry.cast());
            Some(true)
        } else {
            (io::Error::last_os_error().raw_os_error() == Some(ERROR_NOT_FOUND as i32))
                .then_some(false)
        }
    }
}

pub unsafe fn register_window(window: HWND) {
    SetPropW(window, WINDOW_MARKER, 1);
}

pub fn sign_out() -> io::Result<()> {
    unsafe {
        let mut window = 0;
        loop {
            window = FindWindowExW(
                0,
                window,
                windows_sys::w!("CodexLiteWindow"),
                std::ptr::null(),
            );
            if window == 0 {
                break;
            }
            // Stop active ACP processes before clearing shared credentials they may refresh.
            if GetPropW(window, WINDOW_MARKER) != 0 {
                let mut disconnected = 0;
                let delivered = SendMessageTimeoutW(
                    window,
                    DISCONNECT,
                    0,
                    0,
                    SMTO_BLOCK | SMTO_ABORTIFHUNG,
                    1000,
                    &mut disconnected,
                );
                if (delivered == 0 || disconnected != 1) && IsWindow(window) != 0 {
                    return Err(io::Error::other(
                        "Could not disconnect an Antigravity window. Try again.",
                    ));
                }
            }
        }
        remove_credential(CREDENTIAL_TARGET).map(|_| ())
    }
}

unsafe fn remove_credential(target: PCWSTR) -> io::Result<bool> {
    if CredDeleteW(target, CRED_TYPE_GENERIC, 0) != 0 {
        return Ok(true);
    }
    let error = io::Error::last_os_error();
    if error.raw_os_error() == Some(ERROR_NOT_FOUND as i32) {
        Ok(false)
    } else {
        Err(error)
    }
}

pub fn open_usage() -> io::Result<Child> {
    Command::new(antigravity::executable()?)
        .args(["-i", "/usage"])
        .creation_flags(NEW_CONSOLE)
        .spawn()
}

fn google_auth_url(line: &str) -> Option<&str> {
    line.split_whitespace()
        .find(|word| word.starts_with("https://accounts.google.com/o/oauth2/"))
}

pub struct Login {
    child: Child,
    links: Receiver<String>,
    started: Instant,
}

impl Login {
    pub fn start() -> io::Result<Self> {
        let mut child = Command::new(antigravity::executable()?)
            .args(["acp", "--login"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(NO_WINDOW)
            .spawn()?;
        let (send, links) = mpsc::channel();
        for output in [
            Box::new(child.stdout.take().unwrap()) as Box<dyn io::Read + Send>,
            Box::new(child.stderr.take().unwrap()),
        ] {
            let send = send.clone();
            std::thread::spawn(move || {
                for line in BufReader::new(output).lines().map_while(Result::ok) {
                    if let Some(url) = google_auth_url(&line) {
                        let _ = send.send(url.to_owned());
                    }
                }
            });
        }
        Ok(Self {
            child,
            links,
            started: Instant::now(),
        })
    }

    pub fn url(&self) -> Option<String> {
        self.links.try_recv().ok()
    }

    pub fn submit(&mut self, code: &str) -> io::Result<()> {
        let code = code.trim();
        if code.is_empty() || code.len() > 2048 || code.chars().any(char::is_whitespace) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Paste a Google authorization code or callback URL.",
            ));
        }
        let stdin = self.child.stdin.as_mut().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::BrokenPipe,
                "Get a new Google authorization code first.",
            )
        })?;
        writeln!(stdin, "{code}")?;
        self.child.stdin.take();
        Ok(())
    }

    pub fn finished(&mut self) -> Option<bool> {
        match self.child.try_wait() {
            Ok(Some(status)) => Some(status.success()),
            Ok(None) if self.started.elapsed() < Duration::from_secs(600) => None,
            _ => Some(false),
        }
    }
}

impl Drop for Login {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(None)) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sign_out_removes_only_the_requested_windows_credential() {
        use windows_sys::Win32::Security::Credentials::{
            CredWriteW, CREDENTIALW, CRED_PERSIST_SESSION,
        };

        let id = unsafe { windows::Win32::System::Com::CoCreateGuid() }.unwrap();
        let mut target = crate::wide(&format!("CodexLite-signout-test-{id:?}"));
        let mut sentinel = crate::wide(&format!("CodexLite-signout-control-{id:?}"));
        let store_fixture = |name: &mut [u16]| unsafe {
            let mut fixture = *b"fixture";
            let mut credential: CREDENTIALW = std::mem::zeroed();
            credential.Type = CRED_TYPE_GENERIC;
            credential.TargetName = name.as_mut_ptr();
            credential.Persist = CRED_PERSIST_SESSION;
            credential.CredentialBlob = fixture.as_mut_ptr();
            credential.CredentialBlobSize = fixture.len() as u32;
            assert_ne!(
                CredWriteW(&credential, 0),
                0,
                "{}",
                io::Error::last_os_error()
            );
        };
        store_fixture(&mut target);
        store_fixture(&mut sentinel);
        let (first, second, control) = unsafe {
            (
                remove_credential(target.as_ptr()),
                remove_credential(target.as_ptr()),
                remove_credential(sentinel.as_ptr()),
            )
        };
        assert!(first.unwrap());
        assert!(!second.unwrap());
        assert!(control.unwrap());
    }

    #[test]
    fn oauth_link_requires_google_authorization_endpoint() {
        assert_eq!(
            google_auth_url("Open https://accounts.google.com/o/oauth2/v2/auth?state=test"),
            Some("https://accounts.google.com/o/oauth2/v2/auth?state=test")
        );
        assert_eq!(
            google_auth_url("https://accounts.google.com.example/o/oauth2/"),
            None
        );
        assert_eq!(google_auth_url("https://accounts.google.com/other"), None);
    }

    #[test]
    fn usage_displays_live_limits_without_epoch_reset() {
        let report = quota_report(
            "Gemini Models\tWeekly Limit Remaining\t91%\t2026-12-04T05:42:46Z\n\
             Claude and GPT models\tFive Hour Limit Remaining\t100%\t1970-01-01T00:00:00Z\n",
        )
        .unwrap();
        assert!(report.contains("Weekly Limit Remaining  91%\r\nResets 2026-12-04 05:42:46 UTC"));
        assert!(report.contains("Claude and GPT models\r\nFive Hour Limit Remaining  100%"));
        assert!(!report.contains("1970"));
        assert!(quota_report("authentication required").is_none());
    }
}
