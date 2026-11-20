use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub const DEFAULT_ROOT: &str = r"C:\CodexLite";
pub const DEFAULT_WORKSPACE: &str = r"C:\CodexLite\Workspace";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Locations {
    pub workspace: String,
    pub data_dir: String,
}

impl Default for Locations {
    fn default() -> Self {
        Self {
            workspace: DEFAULT_WORKSPACE.into(),
            data_dir: DEFAULT_ROOT.into(),
        }
    }
}

static STARTUP: std::sync::OnceLock<Locations> = std::sync::OnceLock::new();

fn parent(exe: &Path) -> io::Result<&Path> {
    exe.parent()
        .ok_or_else(|| io::Error::other("Could not locate the installation directory."))
}

fn locator(exe: &Path) -> PathBuf {
    exe.with_extension("locations.json")
}

// Earlier updaters leave a versioned backup next to the binary before replacing it.
fn previous_version(exe: &Path) -> Option<&'static str> {
    let stem = exe.file_stem()?.to_str()?;
    let prefix = format!("{stem}.").to_ascii_lowercase();
    let mut previous = None;
    for entry in fs::read_dir(parent(exe).ok()?).ok()?.flatten() {
        if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            continue;
        }
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let name = name.to_ascii_lowercase();
        let Some(version) = name
            .strip_prefix(&prefix)
            .and_then(|name| name.strip_suffix(".bak"))
        else {
            continue;
        };
        if version.starts_with("0.1.1-") {
            return Some("0.1.1");
        }
        if version.starts_with("0.1.0-") {
            previous = Some("0.1.0");
        }
    }
    previous
}

fn load(exe: &Path) -> io::Result<Locations> {
    use serde_json::Value;
    let valid = |value: &Value, key: &str| -> io::Result<String> {
        value[key]
            .as_str()
            .filter(|path| Path::new(path).is_absolute())
            .map(str::to_owned)
            .ok_or_else(|| {
                io::Error::other(format!("Invalid {key} in {}.", locator(exe).display()))
            })
    };
    match fs::read(locator(exe)) {
        Ok(bytes) => {
            let value: Value = serde_json::from_slice(&bytes)?;
            return Ok(Locations {
                workspace: valid(&value, "workspace")?,
                data_dir: valid(&value, "dataDir")?,
            });
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let Some(version) = previous_version(exe) else {
        return Ok(Locations::default());
    };
    let (old_dir, old_default) = if version == "0.1.0" {
        (parent(exe)?, r"D:\Projects")
    } else {
        (Path::new(DEFAULT_ROOT), DEFAULT_ROOT)
    };
    let mut workspace = old_default.to_owned();
    match fs::read(old_dir.join("appearance.json")) {
        Ok(bytes) => {
            let settings: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
            if let Some(path) = settings["workflow"]["workspace"]
                .as_str()
                .filter(|path| Path::new(path).is_absolute())
            {
                workspace = path.to_owned();
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    Ok(Locations {
        workspace,
        data_dir: old_dir.to_string_lossy().into_owned(),
    })
}

fn store(exe: &Path, locations: &Locations) -> io::Result<()> {
    let dest = locator(exe);
    let value = serde_json::json!({"workspace":locations.workspace,"dataDir":locations.data_dir});
    write_json(&dest, &value)
}

pub fn write_json(dest: &Path, value: &serde_json::Value) -> io::Result<()> {
    use std::io::Write;
    let bytes = serde_json::to_vec_pretty(value)?;
    if fs::read(&dest).is_ok_and(|current| current == bytes) {
        return Ok(());
    }
    let nonce = unsafe { windows::Win32::System::Com::CoCreateGuid() }.map_err(io::Error::other)?;
    let tmp = dest.with_extension(format!("{nonce:?}.tmp"));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)?;
    let written = file.write_all(&bytes).and_then(|()| file.sync_all());
    drop(file);
    let result = written.and_then(|()| fs::rename(&tmp, dest));
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

fn ensure_folders(locations: &Locations) -> io::Result<()> {
    fs::create_dir_all(&locations.data_dir)?;
    if locations.workspace == DEFAULT_WORKSPACE {
        fs::create_dir_all(DEFAULT_WORKSPACE)?;
    }
    Ok(())
}

pub fn initialize() -> io::Result<()> {
    let exe = std::env::current_exe()?;
    let locations = load(&exe)?;
    ensure_folders(&locations)?;
    store(&exe, &locations)?;
    let _ = STARTUP.set(locations);
    Ok(())
}

pub fn initial() -> Option<&'static Locations> {
    STARTUP.get()
}

pub fn save(locations: &Locations) -> io::Result<()> {
    if cfg!(test) {
        return Ok(());
    }
    ensure_folders(locations)?;
    store(&std::env::current_exe()?, locations)
}

pub fn data_dir() -> io::Result<PathBuf> {
    #[cfg(test)]
    {
        Ok(parent(&std::env::current_exe()?)?.to_path_buf())
    }
    #[cfg(not(test))]
    {
        Ok(PathBuf::from(
            initial().map_or(DEFAULT_ROOT, |paths| paths.data_dir.as_str()),
        ))
    }
}

pub fn chat_settings() -> io::Result<PathBuf> {
    Ok(data_dir()?.join("chat-settings"))
}

pub struct LastChat {
    file: PathBuf,
    id: Option<String>,
}

impl LastChat {
    pub fn load(file: PathBuf) -> Self {
        let id = fs::read(&file)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<String>(&bytes).ok())
            .filter(|id| crate::schedule::valid_id(id));
        Self { file, id }
    }

    pub fn id(&self) -> Option<&str> {
        self.id.as_deref()
    }

    pub fn remember(&mut self, id: &str) {
        if self.id() != Some(id)
            && crate::schedule::valid_id(id)
            && write_json(&self.file, &serde_json::json!(id)).is_ok()
        {
            self.id = Some(id.to_owned());
        }
    }
}

#[cfg(test)]
#[test]
fn fresh_defaults_and_updates_keep_both_folders() -> io::Result<()> {
    let id = unsafe { windows::Win32::System::Com::CoCreateGuid() }.map_err(io::Error::other)?;
    let root = data_dir()?.join(format!("locations-test-{id:?}"));
    fs::create_dir(&root)?;
    let exe = root.join("Codex Lite.exe");
    assert_eq!(load(&exe)?, Locations::default());
    let old_backup = exe.with_extension("0.1.0-fixture.bak");
    fs::write(&old_backup, [])?;
    assert_eq!(load(&exe)?.data_dir, root.to_string_lossy());
    assert_eq!(load(&exe)?.workspace, r"D:\Projects");
    let old_settings = root.join("appearance.json");
    let chosen = root.join("old workspace");
    fs::write(
        &old_settings,
        serde_json::json!({"workflow":{"workspace":chosen}}).to_string(),
    )?;
    assert_eq!(load(&exe)?.workspace, chosen.to_string_lossy());
    let saved = Locations {
        workspace: root.join("chosen").to_string_lossy().into_owned(),
        data_dir: root.join("data").to_string_lossy().into_owned(),
    };
    store(&exe, &saved)?;
    let newer_backup = exe.with_extension("0.1.1-fixture.bak");
    fs::write(&newer_backup, [])?;
    assert_eq!(load(&exe)?, saved);
    fs::remove_file(locator(&exe))?;
    fs::remove_file(old_settings)?;
    fs::remove_file(old_backup)?;
    fs::remove_file(newer_backup)?;
    fs::remove_dir(root)
}
