use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf, Prefix};

pub struct FileLinks<'a> {
    workspace: &'a Path,
    // Several fragments may name the same file during a transcript render.
    exists: RefCell<HashMap<PathBuf, bool>>,
}

impl<'a> FileLinks<'a> {
    pub fn new(workspace: &'a Path) -> Self {
        Self {
            workspace,
            exists: RefCell::new(HashMap::new()),
        }
    }

    pub fn target(&self, text: &str) -> Option<PathBuf> {
        let uri;
        let path = if is_file_url(text) {
            uri = decode_file_url(text)?;
            &uri
        } else {
            text
        };
        let path = without_location(path);
        let path = path
            .strip_prefix('/')
            .filter(|path| drive_path(path))
            .unwrap_or(path);
        let path = Path::new(path);
        match path.components().next()? {
            Component::Prefix(prefix)
                if matches!(prefix.kind(), Prefix::Disk(_)) && path.is_absolute() => {}
            Component::Normal(_) | Component::CurDir | Component::ParentDir
                if self.workspace.is_absolute() =>
            {
                let path = self.workspace.join(valid_path(path)?);
                return self.exists(&path).then_some(path);
            }
            _ => return None,
        }
        Some(valid_path(path)?.to_path_buf())
    }

    pub fn markdown_target(&self, text: &str) -> Option<PathBuf> {
        if !is_file_url(text) && text.contains('%') {
            if let Some(decoded) =
                decode_bytes(text).and_then(|bytes| String::from_utf8(bytes).ok())
            {
                return self.target(&decoded);
            }
        }
        self.target(text)
    }

    fn exists(&self, path: &Path) -> bool {
        if !matches!(path.components().next(), Some(Component::Prefix(prefix))
            if matches!(prefix.kind(), Prefix::Disk(_)))
        {
            return false;
        }
        if let Some(found) = self.exists.borrow().get(path) {
            return *found;
        }
        let found = path.exists();
        let mut cache = self.exists.borrow_mut();
        if cache.len() < 4096 {
            cache.insert(path.to_path_buf(), found);
        }
        found
    }

    pub fn find(&self, text: &str) -> Option<(usize, usize, PathBuf)> {
        for (start, character) in text.char_indices() {
            if start > 0
                && !text[..start].ends_with(|c: char| {
                    c.is_whitespace() || matches!(c, '"' | '\'' | '(' | '<' | '[' | '=')
                })
            {
                continue;
            }
            let rest = &text[start..];
            // A closing quote identifies the full path, including its spaces.
            let closing = match text[..start].chars().next_back() {
                Some('"') => Some('"'),
                Some('\'') => Some('\''),
                Some('<') => Some('>'),
                _ => None,
            };
            if let Some(end) = closing
                .and_then(|c| rest.find(c))
                .filter(|&end| end <= 1024)
            {
                if let Some(path) = self.target(&rest[..end]) {
                    return Some((start, start + end, path));
                }
            }
            let word = rest.split_whitespace().next().unwrap_or_default();
            let absolute = drive_path(rest)
                || rest.strip_prefix('/').is_some_and(drive_path)
                || is_file_url(rest);
            let relative = (character.is_alphanumeric() || character == '.' || character == '_')
                && !word.contains("://")
                && (word.contains(['/', '\\']) || plausible_basename(word));
            if !absolute && !relative {
                continue;
            }
            let end = rest
                .find(['"', '<', '>', '|', '\r', '\n', '\t'])
                .unwrap_or(rest.len());
            let segment = &rest[..end];
            let first_end = segment.find(char::is_whitespace).unwrap_or(segment.len());
            if first_end == 0 {
                continue;
            }
            let mut ends = Vec::from([first_end]);
            for (index, _) in segment.match_indices(char::is_whitespace) {
                if index > first_end
                    && index <= 1024
                    && ends.len() < 16
                    && !segment[..index].ends_with(char::is_whitespace)
                {
                    ends.push(index);
                }
            }
            if segment.len() <= 1024 && segment.len() > first_end {
                ends.push(segment.len());
            }
            let mut fallback = None;
            for end in ends.into_iter().rev() {
                let candidate = segment[..end].trim_end();
                let stripped = trim_prose(candidate);
                for candidate in [candidate, stripped] {
                    if let Some(path) = self.target(candidate) {
                        if self.exists(&path) {
                            return Some((start, start + candidate.len(), path));
                        }
                        if absolute && end == first_end && candidate == stripped {
                            fallback = Some((start, start + candidate.len(), path));
                        }
                    }
                    if candidate == stripped {
                        break;
                    }
                }
            }
            if fallback.is_some() {
                return fallback;
            }
        }
        None
    }
}

fn drive_path(text: &str) -> bool {
    matches!(text.as_bytes(), [drive, b':', b'/' | b'\\', ..] if drive.is_ascii_alphabetic())
}

fn plausible_basename(word: &str) -> bool {
    let name = without_location(trim_prose(word));
    name.rsplit_once('.').is_some_and(|(stem, extension)| {
        !stem.is_empty()
            && (1..=10).contains(&extension.len())
            && extension.bytes().all(|c| c.is_ascii_alphanumeric())
    }) || matches!(name, "README" | "Makefile" | "Dockerfile" | "LICENSE")
}

fn valid_path(path: &Path) -> Option<&Path> {
    let tail = if drive_path(path.to_str()?) {
        &path.to_str()?[2..]
    } else {
        path.to_str()?
    };
    if tail.contains("://")
        || tail
            .chars()
            .any(|c| c.is_control() || matches!(c, ':' | '<' | '>' | '"' | '|' | '?' | '*'))
    {
        return None;
    }
    // Win32's reserved DOS names are special devices even under an ordinary drive.
    for component in path.components() {
        if let Component::Normal(name) = component {
            let stem = name
                .to_str()?
                .split('.')
                .next()?
                .trim_end()
                .to_ascii_uppercase();
            if matches!(
                stem.as_str(),
                "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
            ) || (stem.starts_with("COM") || stem.starts_with("LPT"))
                && matches!(
                    &stem[3..],
                    "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            {
                return None;
            }
        }
    }
    Some(path)
}

fn without_location(text: &str) -> &str {
    if let Some((path, line)) = text.rsplit_once("#L") {
        if line.split("-L").all(digits) {
            return path;
        }
    }
    let mut path = text;
    for _ in 0..2 {
        let Some((head, tail)) = path.rsplit_once(':') else {
            break;
        };
        if !digits(tail) {
            break;
        }
        path = head;
    }
    path
}

fn digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

fn trim_prose(mut text: &str) -> &str {
    loop {
        let trimmed = text.trim_end_matches(['.', ',', ';', '!', '?', '\'']);
        let trimmed = match trimmed.chars().next_back() {
            Some(')') if trimmed.matches(')').count() > trimmed.matches('(').count() => {
                &trimmed[..trimmed.len() - 1]
            }
            Some(']') if trimmed.matches(']').count() > trimmed.matches('[').count() => {
                &trimmed[..trimmed.len() - 1]
            }
            _ => trimmed,
        };
        if trimmed == text {
            return trimmed;
        }
        text = trimmed;
    }
}

fn is_file_url(text: &str) -> bool {
    text.get(..7)
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("file://"))
}

fn decode_file_url(text: &str) -> Option<String> {
    let (host, path) = text[7..].split_once('/')?;
    if !host.is_empty() && !host.eq_ignore_ascii_case("localhost") {
        return None;
    }
    String::from_utf8(decode_bytes(path)?)
        .ok()
        .filter(|path| drive_path(path))
}

fn decode_bytes(text: &str) -> Option<Vec<u8>> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut source = text.bytes();
    while let Some(byte) = source.next() {
        if byte == b'%' {
            let high = (source.next()? as char).to_digit(16)?;
            let low = (source.next()? as char).to_digit(16)?;
            bytes.push((high * 16 + low) as u8);
        } else {
            bytes.push(byte);
        }
    }
    Some(bytes)
}

fn local_target(path: &Path) -> Option<PathBuf> {
    let path = path.canonicalize().ok()?;
    matches!(path.components().next(), Some(Component::Prefix(prefix))
        if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
    .then_some(path)
}

pub fn open(owner: super::H, path: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let Some(resolved) = local_target(path) else {
        return false;
    };
    let Ok(metadata) = resolved.metadata() else {
        return false;
    };
    let shell_path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    if metadata.is_dir()
        || metadata.is_file() && ordinary_document(path) && ordinary_document(&resolved)
    {
        let result = unsafe {
            ShellExecuteW(
                owner,
                super::wide("open").as_ptr(),
                shell_path.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            )
        };
        if result > 32 {
            return true;
        }
    }
    if metadata.is_file()
        && text_source(path)
        && text_source(&resolved)
        && open_notepad(owner, path)
    {
        return true;
    }
    select_item(path)
}

pub fn reveal(path: &Path) -> bool {
    local_target(path).is_some() && select_item(path)
}

fn explorer_path(path: &Path) -> std::io::Result<PathBuf> {
    // Explorer rejects forward slashes and dot segments in shell display names.
    std::path::absolute(path)
}

fn select_item(path: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::System::Com::{
        CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::{SHOpenFolderAndSelectItems, SHParseDisplayName};
    let Ok(path) = explorer_path(path) else {
        return false;
    };
    let shell_path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    unsafe {
        if CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_err() {
            return false;
        }
        let mut item = std::ptr::null_mut();
        let result = SHParseDisplayName(PCWSTR(shell_path.as_ptr()), None, &mut item, 0, None)
            .and_then(|_| SHOpenFolderAndSelectItems(item, None, 0));
        if !item.is_null() {
            CoTaskMemFree(Some(item.cast()));
        }
        CoUninitialize();
        result.is_ok()
    }
}

pub fn open_notepad(owner: super::H, path: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let Some(resolved) = local_target(path) else {
        return false;
    };
    let Some(system) = std::env::var_os("SystemRoot") else {
        return false;
    };
    if !text_source(path) || !text_source(&resolved) || !resolved.is_file() {
        return false;
    }
    let editor = PathBuf::from(system).join(r"System32\notepad.exe");
    let spaced = format!("\"{}\"", path.display());
    let program: Vec<u16> = editor.as_os_str().encode_wide().chain([0]).collect();
    unsafe {
        ShellExecuteW(
            owner,
            super::wide("open").as_ptr(),
            program.as_ptr(),
            super::wide(&spaced).as_ptr(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        ) > 32
    }
}

pub fn contents(path: &Path) -> std::io::Result<String> {
    let resolved = local_target(path)
        .filter(|target| text_source(path) && text_source(target) && target.is_file())
        .ok_or_else(|| std::io::Error::other("This link does not point to a local text file."))?;
    let bytes = super::personal::read_limited(&resolved, 8 * 1024 * 1024)?;
    let text = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes);
    std::str::from_utf8(text)
        .map(str::to_owned)
        .map_err(std::io::Error::other)
}

pub fn text_source(path: &Path) -> bool {
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default();
    matches!(
        extension.to_ascii_lowercase().as_str(),
        "txt"
            | "md"
            | "log"
            | "csv"
            | "json"
            | "toml"
            | "yaml"
            | "yml"
            | "rs"
            | "c"
            | "h"
            | "cpp"
            | "hpp"
            | "py"
            | "js"
            | "ts"
            | "ps1"
            | "sh"
            | "bat"
            | "cmd"
            | "ini"
    ) || path
        .file_name()
        .and_then(|value| value.to_str())
        .is_some_and(|name| matches!(name, "README" | "Makefile" | "Dockerfile" | "LICENSE"))
}

fn ordinary_document(path: &Path) -> bool {
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default();
    matches!(
        extension.to_ascii_lowercase().as_str(),
        "txt"
            | "md"
            | "log"
            | "csv"
            | "json"
            | "toml"
            | "yaml"
            | "yml"
            | "rs"
            | "c"
            | "h"
            | "cpp"
            | "hpp"
            | "pdf"
            | "png"
            | "jpg"
            | "jpeg"
            | "gif"
            | "bmp"
            | "webp"
            | "wav"
            | "mp3"
            | "flac"
            | "m4a"
            | "mp4"
            | "mkv"
            | "webm"
            | "mov"
            | "zip"
            | "7z"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_with_spaces_and_line_suffixes_resolve_to_the_file() {
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR"));
        let links = FileLinks::new(workspace);
        let file = workspace.join("src").join("document.rs");
        let path = file.display().to_string();
        let sentence = format!("Open {path}:42:7, then review the source.");
        let (left, right, resolved) = links.find(&sentence).unwrap();
        assert_eq!(&sentence[left..right], format!("{path}:42:7"));
        assert_eq!(resolved, file);
        assert_eq!(links.target(r"src\document.rs:42"), Some(file.clone()));
        let forward = path.replace('\\', "/").replace(' ', "%20");
        let uri = format!("file:///{forward}#L42");
        assert_eq!(links.markdown_target(&uri), Some(file.clone()));
        assert_eq!(links.markdown_target(&format!("/{forward}:42")), Some(file));
    }

    #[test]
    fn local_links_ignore_schemes_devices_and_network_shares() {
        let links = FileLinks::new(Path::new(env!("CARGO_MANIFEST_DIR")));
        assert!(links.markdown_target("https://example.com/file").is_none());
        assert!(links
            .markdown_target("file://example.com/share/file.txt")
            .is_none());
        assert!(links.target(r"\\\\example.com\share\file.txt").is_none());
        assert!(links.target(r"C:\NUL.txt").is_none());
        assert!(links
            .find("Nothing about these sentences is a link.")
            .is_none());
        assert!(!ordinary_document(Path::new("launch.cmd")));
        assert!(!ordinary_document(Path::new("shortcut.lnk")));
    }

    #[test]
    fn explorer_normalizes_markdown_path_separators_and_dot_segments() {
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR"));
        let expected = workspace.join("Cargo.toml");
        let forward = expected.to_str().unwrap().replace('\\', "/");
        let links = FileLinks::new(workspace);
        for link in [forward.as_str(), "./src/../Cargo.toml"] {
            let path = links.markdown_target(link).unwrap();
            assert_eq!(
                explorer_path(&path).unwrap().as_os_str(),
                expected.as_os_str()
            );
        }
    }
}
