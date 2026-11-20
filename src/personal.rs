use super::*;
use std::{
    fs,
    io::{self, Read, Write},
    path::PathBuf,
};

const MAX_BYTES: usize = 1024 * 1024;

fn codex_home() -> io::Result<PathBuf> {
    std::env::var_os("CODEX_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("USERPROFILE").map(|profile| PathBuf::from(profile).join(".codex"))
        })
        .filter(|path| path.is_absolute())
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "Could not locate the Codex home folder.",
            )
        })
}

fn resolve_file(path: PathBuf) -> io::Result<PathBuf> {
    match fs::canonicalize(&path) {
        Ok(target) => Ok(target),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(path),
        Err(error) => Err(error),
    }
}

fn global_instructions(dir: &Path) -> io::Result<(PathBuf, Option<Vec<u8>>)> {
    // Match the app server's precedence and edit the target of a symlink.
    let override_path = resolve_file(dir.join("AGENTS.override.md"))?;
    if let Some(bytes) = read_instructions(&override_path)? {
        if !String::from_utf8_lossy(&bytes).trim().is_empty() {
            return Ok((override_path, Some(bytes)));
        }
    }
    let path = resolve_file(dir.join("AGENTS.md"))?;
    let original = read_instructions(&path)?;
    Ok((path, original))
}

pub(crate) fn read_limited(path: &Path, max: usize) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(max as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > max {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "This file is too large for the editor.",
        ));
    }
    Ok(bytes)
}

fn read_instructions(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match read_limited(path, MAX_BYTES) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn write_instructions(path: &Path, original: Option<&[u8]>, contents: &[u8]) -> io::Result<()> {
    if contents.len() > MAX_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Instructions exceed the 1 MB editor limit.",
        ));
    }
    let temporary = path.with_extension(format!("md.codex-lite-{}.tmp", std::process::id()));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)?;
    let written = file.write_all(contents).and_then(|_| file.sync_all());
    drop(file);
    let result = written.and_then(|_| {
        if read_instructions(path)?.as_deref() != original {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "The file changed while you edited it. Reopen it and merge your changes.",
            ));
        }
        fs::rename(&temporary, path)
    });
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

pub unsafe fn edit(owner: H) -> io::Result<()> {
    let dir = codex_home()?;
    let (path, original) = global_instructions(&dir)?;
    let raw = original.as_deref().unwrap_or_default();
    let (bom, raw) = raw
        .strip_prefix(&[0xef, 0xbb, 0xbf])
        .map_or((false, raw), |text| (true, text));
    let old = std::str::from_utf8(raw)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    // Win32 stores the editor's line breaks as CRLF.
    let to_control = |text: &str| text.replace("\r\n", "\n").replace('\n', "\r\n");
    let old_in_control = to_control(old);
    let shown_path = path.to_string_lossy();
    let label = if matches!(path.components().next(), Some(std::path::Component::Prefix(prefix))
        if matches!(prefix.kind(), std::path::Prefix::VerbatimDisk(_)))
    {
        shown_path.strip_prefix(r"\\?\").unwrap_or(&shown_path)
    } else {
        &shown_path
    };
    let Some(entered) = form::show_editor(owner, "Global AGENTS.md", label, &old_in_control) else {
        return Ok(());
    };
    if entered == old_in_control {
        return Ok(());
    }
    if global_instructions(&dir)?.0 != path {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "The active global instructions file changed. Reopen the editor before saving.",
        ));
    }
    let contents = if old.contains("\r\n") || old.is_empty() {
        entered
    } else {
        entered.replace("\r\n", "\n")
    };
    let mut bytes = Vec::with_capacity(contents.len() + 3);
    if bom {
        bytes.extend([0xef, 0xbb, 0xbf]);
    }
    bytes.extend(contents.as_bytes());
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    write_instructions(&path, original.as_deref(), &bytes)
}

#[cfg(test)]
#[test]
fn editor_saves_to_the_same_nonempty_override_codex_uses() -> io::Result<()> {
    let id = unsafe { windows::Win32::System::Com::CoCreateGuid() }.map_err(io::Error::other)?;
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("instructions-test-{id:?}"));
    fs::create_dir(&dir)?;
    let primary = dir.join("AGENTS.md");
    let override_file = dir.join("AGENTS.override.md");
    assert_eq!(global_instructions(&dir)?, (primary.clone(), None));
    fs::write(&primary, b"Default instructions\n")?;
    fs::write(&override_file, b" \r\n")?;
    assert_eq!(global_instructions(&dir)?.0, fs::canonicalize(&primary)?);

    fs::write(&override_file, b"Active instructions\n")?;
    let (active, original) = global_instructions(&dir)?;
    assert_eq!(active, fs::canonicalize(&override_file)?);
    assert_eq!(
        original.as_deref(),
        Some(b"Active instructions\n".as_slice())
    );
    write_instructions(&active, original.as_deref(), b"Revised instructions\n")?;
    assert_eq!(fs::read(&override_file)?, b"Revised instructions\n");
    assert_eq!(fs::read(&primary)?, b"Default instructions\n");

    fs::remove_file(override_file)?;
    fs::remove_file(primary)?;
    fs::remove_dir(dir)
}
