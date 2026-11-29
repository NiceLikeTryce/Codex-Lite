use crate::antigravity;
use std::{
    io::{self, BufRead, BufReader, Write},
    os::windows::process::CommandExt,
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver},
    time::{Duration, Instant},
};
const NO_WINDOW: u32 = 0x08000000;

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

}
