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
    Quotas(Vec<Quota>),
    SignedOut,
    Unavailable(String),
}

pub struct Quota {
    group: String,
    minutes: u32,
    remaining: u8,
    resets_at: Option<i64>,
}

impl Usage {
    pub fn message(&self) -> String {
        match self {
            Self::Quotas(quotas) => quotas
                .iter()
                .map(|quota| {
                    let window = if quota.minutes == 10080 {
                        "Weekly"
                    } else {
                        "5-hour"
                    };
                    let reset = quota.resets_at.map_or(String::new(), |time| {
                        format!(
                            "\r\n{}",
                            crate::footer::limit_reset_text(Some(time), "Quota")
                        )
                    });
                    format!(
                        "{}\r\n{window} limit · {}% remaining{reset}",
                        quota.group, quota.remaining
                    )
                })
                .collect::<Vec<_>>()
                .join("\r\n\r\n"),
            Self::SignedOut => "Sign in under Connections to see your Antigravity quotas.".into(),
            Self::Unavailable(message) => message.clone(),
        }
    }

    pub fn rate_limits(&self) -> serde_json::Value {
        let mut groups = serde_json::Map::new();
        if let Self::Quotas(quotas) = self {
            for quota in quotas {
                let key = model_group(&quota.group).unwrap_or(&quota.group);
                let group = groups
                    .entry(key.to_owned())
                    .or_insert_with(|| serde_json::json!({"limitId":key,"limitName":quota.group}));
                let slot = if quota.minutes == 10080 {
                    "secondary"
                } else {
                    "primary"
                };
                group[slot] = serde_json::json!({
                    "windowDurationMins": quota.minutes,
                    "usedPercent": 100 - quota.remaining,
                    "resetsAt": quota.resets_at,
                });
            }
        }
        serde_json::json!({
            "rateLimitsByLimitId": groups,
            "signInRequired": matches!(self, Self::SignedOut),
        })
    }
}

pub fn model_group(name: &str) -> Option<&'static str> {
    let model = name.trim().to_ascii_lowercase();
    if model.starts_with("gemini") {
        Some("gemini")
    } else if model.starts_with("claude") || model.starts_with("gpt") {
        Some("claude-gpt")
    } else {
        None
    }
}

fn reset_timestamp(reset: &str) -> Option<i64> {
    use windows_sys::Win32::{
        Foundation::{FILETIME, SYSTEMTIME},
        System::Time::SystemTimeToFileTime,
    };
    let (date, clock) = reset.strip_suffix('Z')?.split_once('T')?;
    let mut date = date.split('-');
    let mut clock = clock.split(':');
    let utc = SYSTEMTIME {
        wYear: date.next()?.parse().ok()?,
        wMonth: date.next()?.parse().ok()?,
        wDay: date.next()?.parse().ok()?,
        wHour: clock.next()?.parse().ok()?,
        wMinute: clock.next()?.parse().ok()?,
        wSecond: clock.next()?.split('.').next()?.parse().ok()?,
        wDayOfWeek: 0,
        wMilliseconds: 0,
    };
    if date.next().is_some() || clock.next().is_some() {
        return None;
    }
    let mut file = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    if unsafe { SystemTimeToFileTime(&utc, &mut file) } == 0 {
        return None;
    }
    let ticks = (u64::from(file.dwHighDateTime) << 32) | u64::from(file.dwLowDateTime);
    let timestamp = (ticks / 10_000_000) as i64 - 11_644_473_600;
    (timestamp > 0).then_some(timestamp)
}

fn quota_report(output: &str) -> Vec<Quota> {
    output
        .lines()
        .filter_map(|line| {
            let mut columns = line.split('\t').map(str::trim);
            let group = columns.next()?;
            let minutes = match columns.next()?.to_ascii_lowercase().as_str() {
                "weekly limit remaining" => 10080,
                "five hour limit remaining"
                | "five-hour limit remaining"
                | "5-hour limit remaining" => 300,
                _ => return None,
            };
            let remaining = columns.next()?.strip_suffix('%')?.parse::<u8>().ok()?;
            if group.is_empty() || remaining > 100 {
                return None;
            }
            Some(Quota {
                group: group.into(),
                minutes,
                remaining,
                resets_at: columns.next().and_then(reset_timestamp),
            })
        })
        .take(32)
        .collect()
}

pub fn read_usage() -> Usage {
    let result = antigravity::executable().and_then(|exe| {
        Command::new(exe)
            .args(["--print-timeout", "12s", "-p", "/usage"])
            .stdin(Stdio::null())
            .creation_flags(NO_WINDOW)
            .output()
    });
    match result {
        Ok(output) => {
            let report = String::from_utf8_lossy(&output.stdout);
            let diagnostics = String::from_utf8_lossy(&output.stderr);
            let signed_out = [report.as_ref(), diagnostics.as_ref()]
                .iter()
                .any(|source| {
                    let source = source.to_ascii_lowercase();
                    [
                        "authentication required",
                        "not authenticated",
                        "please log in",
                        "please sign in",
                    ]
                    .iter()
                    .any(|message| source.contains(message))
                });
            let quotas = quota_report(&report);
            if output.status.success() && !quotas.is_empty() {
                Usage::Quotas(quotas)
            } else if signed_out {
                Usage::SignedOut
            } else {
                Usage::Unavailable("Antigravity quotas are unavailable. Try refreshing.".into())
            }
        }
        Err(error) => Usage::Unavailable(error.to_string()),
    }
}

pub fn check_usage() -> Receiver<Usage> {
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = send.send(read_usage());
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
        let usage = Usage::Quotas(quota_report(
            "Gemini Models\tWeekly Limit Remaining\t91%\t2026-12-04T05:42:46Z\n\
             Claude and GPT models\tWeekly Limit Remaining\t82%\t1970-01-01T00:00:00Z\n\
             Claude and GPT models\tFive Hour Limit Remaining\t100%\t1970-01-01T00:00:00Z\n",
        ));
        let report = usage.message();
        assert!(report.contains("Weekly limit · 91% remaining\r\nQuota resets"));
        assert!(report.contains("Claude and GPT models\r\n5-hour limit · 100% remaining"));
        assert!(!report.contains("1970"));
        assert!(quota_report("authentication required").is_empty());
        let groups = usage.rate_limits();
        let buckets = &groups["rateLimitsByLimitId"];
        assert_eq!(model_group("Gemini-4-hydrogen-high"), Some("gemini"));
        assert_eq!(model_group("gpt-oss-120b-medium"), Some("claude-gpt"));
        assert_eq!(buckets["gemini"]["secondary"]["usedPercent"], 9);
        assert_eq!(buckets["claude-gpt"]["secondary"]["usedPercent"], 18);
        assert!(buckets["claude-gpt"]["secondary"]["resetsAt"].is_null());
        assert_eq!(buckets["claude-gpt"]["primary"]["windowDurationMins"], 300);
        assert_eq!(reset_timestamp("1970-01-08T00:00:00Z"), Some(604800));
    }
}
