//! Line-delimited JSON-RPC over a private child process's standard streams.
use serde_json::{json, Value};
use std::{
    env,
    io::{self, BufRead, BufReader, Write},
    os::windows::process::CommandExt,
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::{Duration, Instant},
};

pub struct Server {
    child: Option<Child>,
    input: Option<Sender<Value>>,
    pub events: Receiver<Result<Value, String>>,
    pub antigravity: bool,
}
impl Server {
    pub fn offline(antigravity: bool) -> Self {
        Self { child: None, input: None, events: mpsc::channel().1, antigravity, }
    }

    pub fn launch(window: isize) -> io::Result<Self> {
        if super::antigravity::requested() {
            let executable = super::antigravity::executable()?;
            return Self::spawn(window, executable, "acp", true);
        }
        Self::spawn(window, Self::codex_executable()?, "app-server", false)
    }

    pub fn codex_executable() -> io::Result<PathBuf> {
        if let Ok(dir) = crate::paths::data_dir() {
            let exe = dir.join("runtime/codex/bin/codex.exe");
            if exe.is_file() {
                return Ok(exe);
            }
        }
        let mut paths: Vec<PathBuf> = vec![];
        if let Some(local) = env::var_os("LOCALAPPDATA") {
            let local = PathBuf::from(local);
            let standalone = local.join("Programs/OpenAI/Codex/bin/codex.exe");
            if standalone.is_file() {
                paths.push(standalone);
            }
            let bin = local.join("OpenAI/Codex/bin");
            if let Ok(entries) = bin.read_dir() {
                let mut versions: Vec<_> = entries
                    .flatten()
                    .map(|e| e.path().join("codex.exe"))
                    .filter(|p| p.is_file())
                    .collect();
                versions.sort_by_key(|p| {
                    std::cmp::Reverse(p.metadata().and_then(|m| m.modified()).ok())
                });
                paths.extend(versions);
            }
        }
        let path = env::var_os("PATH").unwrap_or_default();
        paths.extend(
            env::split_paths(&path)
                .filter(|p| p.is_absolute())
                .map(|p| p.join("codex.exe"))
                .filter(|p| p.is_file()),
        );
        paths.into_iter().next().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "Install the official Codex CLI first.",
            )
        })
    }

    fn spawn(window: isize, exe: PathBuf, command: &str, antigravity: bool) -> io::Result<Self> {
        let mut child = Command::new(exe)
            .arg(command)
            .current_dir(crate::paths::data_dir()?)
            .creation_flags(0x08000000)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let stdout = child.stdout.take().unwrap();
        let mut stdin = child.stdin.take().unwrap();
        // Backpressure keeps a slow UI from accumulating an unlimited event backlog.
        let (tx, events) = mpsc::sync_channel(32);
        let (input, rx) = mpsc::channel::<Value>();
        let wake = move || {
            if window != 0 {
                unsafe {
                    windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(
                        window,
                        super::SERVER_READY,
                        0,
                        0,
                    );
                }
            }
        };
        if antigravity {
            super::antigravity::bridge(stdout, stdin, rx, tx, wake);
            return Ok(Self {
                child: Some(child),
                input: Some(input),
                events,
                antigravity: true,
            });
        }
        let failures = tx.clone();
        thread::spawn(move || {
            for message in rx {
                if writeln!(stdin, "{}", message)
                    .and_then(|_| stdin.flush())
                    .is_err()
                {
                    let _ = failures.send(Err("App server input closed.".into()));
                    wake();
                    break;
                }
            }
        });
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                match line {
                    Ok(s) => {
                        if let Ok(v) = serde_json::from_str(&s) {
                            if tx.send(Ok(v)).is_err() {
                                return;
                            }
                            wake();
                        }
                    }
                    Err(_) => break,
                }
            }
            let _ = tx.send(Err(
                "App server disconnected. Reopen Codex Lite to reconnect.".into(),
            ));
            wake();
        });
        Ok(Self {
            child: Some(child),
            input: Some(input),
            events,
            antigravity: false,
        })
    }
    pub fn send(&self, v: Value) {
        if let Some(input) = &self.input {
            let _ = input.send(v);
        }
    }
    pub fn responder(&self) -> Option<Sender<Value>> {
        self.input.clone()
    }

    pub fn release_remote_for_exit(&self) {
        if self.input.is_none() {
            return;
        }
        if self.antigravity {
            return;
        }
        const ID: &str = "codex-lite-release-remote-before-exit";
        self.send(json!({
            "id": ID,
            "method": "remoteControl/disable",
            "params": {"ephemeral": true}
        }));
        let deadline = Instant::now() + Duration::from_secs(2);
        while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
            match self.events.recv_timeout(remaining) {
                Ok(Ok(message)) if message["id"] == ID => break,
                Ok(Ok(_)) => {}
                _ => break,
            }
        }
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        self.input.take();
        let Some(child) = &mut self.child else {
            return;
        };
        for _ in 0..20 {
            if matches!(child.try_wait(), Ok(Some(_))) {
                return;
            }
            thread::sleep(std::time::Duration::from_millis(50));
        }
        let _ = child.kill();
        let _ = child.wait();
    }
}
