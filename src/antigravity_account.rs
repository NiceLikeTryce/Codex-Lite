use crate::antigravity;
use std::{
    io::{self, BufRead, BufReader, Write},
    os::windows::process::CommandExt,
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver},
    time::{Duration, Instant},
};

const NO_WINDOW: u32 = 0x08000000;
const NEW_CONSOLE: u32 = 0x00000010;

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

pub fn sign_out() -> io::Result<Child> {
    // The provider's interactive /logout handles credential cleanup and account selection.
    Command::new(antigravity::executable()?)
        .args(["-i", "/logout"])
        .creation_flags(NEW_CONSOLE)
        .spawn()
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
