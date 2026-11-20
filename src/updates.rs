use super::*;
use std::{
    fmt::Write as _,
    fs::{self, OpenOptions},
    io::{self, Write as _},
    os::windows::{fs::OpenOptionsExt, process::CommandExt},
    path::PathBuf,
    process::{Command, Stdio},
    sync::Mutex,
};
use windows_sys::Win32::Security::Cryptography::{
    BCryptCloseAlgorithmProvider, BCryptHash, BCryptOpenAlgorithmProvider,
};

pub const BUTTON: i32 = 2333;
pub const STATUS: i32 = 2334;
pub const READY: u32 = WM_APP + 91;
// A replacement repository gets its own ID even when it reuses the same name.
const REPO: &str = "repositories/1465706880";
const ASSET: &str = "Codex-Lite-windows-x64.exe";
const VERSION: &str = env!("CARGO_PKG_VERSION");
const MAX_BYTES: usize = 64 * 1024 * 1024;

#[derive(Clone)]
struct Release {
    tag: String,
    asset_id: u64,
    bytes: usize,
    digest: String,
}

enum State {
    Unchecked,
    Checking,
    Current,
    Available(Release),
    Installing,
    Installed(String),
    Failed(String),
}

static STATE: Mutex<State> = Mutex::new(State::Unchecked);

pub fn installing() -> bool {
    matches!(*STATE.lock().unwrap(), State::Installing)
}

pub unsafe fn render(pane: H) {
    let state = STATE.lock().unwrap();
    let (caption, status, enabled) = match &*state {
        State::Unchecked => ("Check for updates", format!("Version {VERSION}"), true),
        State::Checking => ("Check for updates", "Checking GitHub…".into(), false),
        State::Current => (
            "Check for updates",
            format!("Version {VERSION} is up to date."),
            true,
        ),
        State::Available(release) => (
            "Install update",
            format!("Update available ({})", release.tag),
            true,
        ),
        State::Installing => (
            "Install update",
            "Downloading and verifying update…".into(),
            false,
        ),
        State::Installed(tag) => (
            "Update installed",
            format!("{tag} installed. Select Restart App to finish."),
            false,
        ),
        State::Failed(message) => ("Check for updates", message.clone(), true),
    };
    let button = GetDlgItem(pane, BUTTON);
    set(button, caption);
    EnableWindow(button, enabled as i32);
    InvalidateRect(button, std::ptr::null(), 0);
    set(GetDlgItem(pane, STATUS), &status);
}

pub unsafe fn opened(pane: H) {
    let unchecked = matches!(*STATE.lock().unwrap(), State::Unchecked);
    if !cfg!(test) && unchecked {
        pressed(pane);
    } else {
        render(pane);
    }
}

pub unsafe fn pressed(pane: H) {
    let owner = GetParent(pane);
    let action = {
        let mut state = STATE.lock().unwrap();
        let action = match &*state {
            State::Checking | State::Installing | State::Installed(_) => return,
            State::Available(release) => Some(release.clone()),
            _ => None,
        };
        *state = if action.is_some() {
            State::Installing
        } else {
            State::Checking
        };
        action
    };
    render(pane);
    std::thread::spawn(move || {
        let result = if let Some(release) = action {
            install(&release).map(|()| State::Installed(release.tag))
        } else {
            latest().map(|release| release.map_or(State::Current, State::Available))
        };
        *STATE.lock().unwrap() = result.unwrap_or_else(|error| State::Failed(error.to_string()));
        unsafe {
            PostMessageW(owner, READY, 0, 0);
        }
    });
}

fn gh(endpoint: &str, accept: &str) -> io::Result<Vec<u8>> {
    let program = ["ProgramFiles", "LOCALAPPDATA"]
        .into_iter()
        .filter_map(std::env::var_os)
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .flat_map(|dir| {
            [
                dir.join(r"GitHub CLI\gh.exe"),
                dir.join(r"Programs\GitHub CLI\gh.exe"),
            ]
        })
        .find(|file| file.is_file())
        .ok_or_else(|| io::Error::other("GitHub CLI is required to check this private repo."))?;
    let result = Command::new(program)
        .args([
            "api",
            "--hostname",
            "github.com",
            endpoint,
            "-H",
            &format!("Accept: {accept}"),
        ])
        .env("GH_PROMPT_DISABLED", "1")
        .creation_flags(0x0800_0000)
        .stdin(Stdio::null())
        .output()?;
    if !result.status.success() {
        return Err(io::Error::other(
            "GitHub release unavailable. Check GitHub CLI sign-in.",
        ));
    }
    Ok(result.stdout)
}

fn version(tag: &str) -> Option<[u32; 3]> {
    let mut parts = tag.strip_prefix('v').unwrap_or(tag).split('.');
    let value = [
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    ];
    parts.next().is_none().then_some(value)
}

fn release_from_json(data: &Value, current: &str) -> io::Result<Option<Release>> {
    let tag = data["tag_name"]
        .as_str()
        .filter(|tag| tag.starts_with('v'))
        .ok_or_else(|| io::Error::other("The latest GitHub release is missing a version tag."))?;
    let newest = version(tag)
        .ok_or_else(|| io::Error::other("The latest GitHub tag has an invalid version."))?;
    if newest <= version(current).unwrap_or_default()
        || data["draft"] == true
        || data["prerelease"] == true
    {
        return Ok(None);
    }
    let missing =
        || io::Error::other("The latest release is missing a verified Windows executable.");
    let asset = data["assets"]
        .as_array()
        .and_then(|assets| {
            assets
                .iter()
                .find(|asset| asset["name"] == ASSET && asset["state"] == "uploaded")
        })
        .ok_or_else(missing)?;
    let bytes = asset["size"]
        .as_u64()
        .and_then(|size| usize::try_from(size).ok())
        .filter(|size| (1..=MAX_BYTES).contains(size))
        .ok_or_else(missing)?;
    let digest = asset["digest"]
        .as_str()
        .and_then(|hash| hash.strip_prefix("sha256:"))
        .filter(|hash| hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .ok_or_else(missing)?;
    let asset_id = asset["id"]
        .as_u64()
        .filter(|id| *id != 0)
        .ok_or_else(missing)?;
    Ok(Some(Release {
        tag: tag.into(),
        asset_id,
        bytes,
        digest: digest.into(),
    }))
}

fn latest() -> io::Result<Option<Release>> {
    let data = gh(
        &format!("{REPO}/releases/latest"),
        "application/vnd.github+json",
    )?;
    release_from_json(&serde_json::from_slice(&data)?, VERSION)
}

fn sha256(data: &[u8]) -> io::Result<String> {
    let mut digest = [0u8; 32];
    unsafe {
        let mut algorithm = std::ptr::null_mut();
        let status = BCryptOpenAlgorithmProvider(
            &mut algorithm,
            wide("SHA256").as_ptr(),
            std::ptr::null(),
            0,
        );
        if status < 0 {
            return Err(io::Error::other("Windows could not initialize SHA-256."));
        }
        let status = BCryptHash(
            algorithm,
            std::ptr::null(),
            0,
            data.as_ptr(),
            data.len() as u32,
            digest.as_mut_ptr(),
            digest.len() as u32,
        );
        BCryptCloseAlgorithmProvider(algorithm, 0);
        if status < 0 {
            return Err(io::Error::other(
                "Windows could not verify the update hash.",
            ));
        }
    }
    let mut text = String::with_capacity(64);
    for byte in digest {
        let _ = write!(text, "{byte:02x}");
    }
    Ok(text)
}

fn install(release: &Release) -> io::Result<()> {
    let data = gh(
        &format!("{REPO}/releases/assets/{}", release.asset_id),
        "application/octet-stream",
    )?;
    if data.len() != release.bytes
        || !data.starts_with(b"MZ")
        || !sha256(&data)?.eq_ignore_ascii_case(&release.digest)
    {
        return Err(io::Error::other(
            "Update verification failed. Check the GitHub release.",
        ));
    }
    let installed = std::env::current_exe()?;
    let _lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .share_mode(0)
        .open(installed.with_extension("update-lock"))
        .map_err(|_| io::Error::other("Could not lock the install folder for an update."))?;
    let nonce = unsafe { windows::Win32::System::Com::CoCreateGuid() }.map_err(io::Error::other)?;
    let staged = installed.with_extension(format!("update-{nonce:?}.tmp"));
    let backup = installed.with_extension(format!("{VERSION}-{nonce:?}.bak"));
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&staged)?;
    let written = file.write_all(&data).and_then(|()| file.sync_all());
    drop(file);
    let result = written.and_then(|()| {
        fs::rename(&installed, &backup)?;
        if let Err(error) = fs::rename(&staged, &installed) {
            fs::rename(&backup, &installed).map_err(|restore| {
                io::Error::other(format!("Restore {}. {restore}", backup.display()))
            })?;
            return Err(error);
        }
        Ok(())
    });
    if result.is_err() {
        let _ = fs::remove_file(staged);
    }
    result
}

#[cfg(test)]
#[test]
fn parses_newer_stable_release_and_checks_digest() {
    let digest = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    assert_eq!(sha256(b"abc").unwrap(), digest);
    let mut release = json!({"tag_name":"v0.10.0", "assets":[{"name":ASSET,"state":"uploaded","size":10,"id":2,"digest":format!("sha256:{digest}")}]});
    assert_eq!(
        release_from_json(&release, "0.9.0")
            .unwrap()
            .unwrap()
            .asset_id,
        2
    );
    assert!(release_from_json(&release, "0.10.0").unwrap().is_none());
    release["prerelease"] = json!(true);
    assert!(release_from_json(&release, "0.9.0").unwrap().is_none());
    release["prerelease"] = json!(false);
    release["assets"][0]["digest"] = Value::Null;
    assert!(release_from_json(&release, "0.9.0").is_err());
}
