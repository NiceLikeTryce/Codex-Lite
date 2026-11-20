use super::*;
use appearance::MenuIcon;
use chatmenu::add_icon_row;
use std::{
    os::windows::process::CommandExt,
    path::PathBuf,
    process::{Command, Stdio},
};

pub const DOWNLOAD_DONE: u32 = WM_APP + 90;

const OPEN: usize = 1;
const COPY_TARGET: usize = 2;
const COPY_SELECTION: usize = 3;
const REVEAL: usize = 4;
const COPY_RELATIVE: usize = 5;
const COPY_CONTENTS: usize = 6;
const NOTEPAD: usize = 7;
const SAVE_LINK: usize = 8;

impl App {
    pub unsafe fn document_context_menu(&mut self, action: document::Action, at: POINT) {
        match action {
            document::Action::OpenPath(path) => self.path_context_menu(path, at),
            document::Action::OpenLink(url) => self.link_context_menu(url, at),
            _ => {}
        }
    }

    unsafe fn path_context_menu(&mut self, path: PathBuf, at: POINT) {
        let editable = file_links::text_source(&path);
        let relative = path
            .strip_prefix(Path::new(&self.workspace))
            .ok()
            .filter(|part| !part.as_os_str().is_empty())
            .map(|part| part.display().to_string());
        let selection = has_selection(self.output);
        let choice = chatmenu::popup_at(self.w, at, self.font, 0, 0, |menu| {
            add_icon_row(menu, OPEN, "Open", MenuIcon::Open, false, 0);
            if editable {
                let apps = CreatePopupMenu();
                if apps != 0 {
                    add_icon_row(apps, NOTEPAD, "Notepad", MenuIcon::Document, false, 0);
                    add_icon_row(menu, 110, "Open with", MenuIcon::App, false, apps);
                }
            }
            add_icon_row(
                menu,
                REVEAL,
                "Show in File Explorer",
                MenuIcon::Folder,
                false,
                0,
            );
            chatmenu::add_row(menu, 111, "", "", true, 0);
            if selection {
                add_icon_row(
                    menu,
                    COPY_SELECTION,
                    "Copy selection",
                    MenuIcon::Copy,
                    false,
                    0,
                );
            }
            add_icon_row(menu, COPY_TARGET, "Copy path", MenuIcon::Copy, false, 0);
            if relative.is_some() {
                add_icon_row(
                    menu,
                    COPY_RELATIVE,
                    "Copy relative path",
                    MenuIcon::Copy,
                    false,
                    0,
                );
            }
            if editable {
                add_icon_row(
                    menu,
                    COPY_CONTENTS,
                    "Copy file contents",
                    MenuIcon::Copy,
                    false,
                    0,
                );
            }
        });
        match choice {
            OPEN => self.use_document_action(document::Action::OpenPath(path)),
            REVEAL => {
                if !file_links::reveal(&path) {
                    self.info("Could not show that item in File Explorer.");
                }
            }
            NOTEPAD => {
                if !file_links::open_notepad(self.w, &path) {
                    self.info("Could not open the file in Notepad.");
                }
            }
            COPY_TARGET => self.copy_transcript_value(&path.display().to_string()),
            COPY_RELATIVE => {
                if let Some(relative) = relative {
                    self.copy_transcript_value(&relative);
                }
            }
            COPY_CONTENTS => match file_links::contents(&path) {
                Ok(contents) => self.copy_transcript_value(&contents),
                Err(error) => self.info(&format!("Could not copy file contents. {error}")),
            },
            COPY_SELECTION => {
                SendMessageW(self.output, WM_COPY, 0, 0);
            }
            _ => {}
        }
    }

    unsafe fn link_context_menu(&mut self, url: String, at: POINT) {
        if !document::web_url(&url) {
            return;
        }
        let selection = has_selection(self.output);
        let curl = curl_program();
        let choice = chatmenu::popup_at(self.w, at, self.font, 0, 0, |menu| {
            add_icon_row(menu, OPEN, "Open link", MenuIcon::Open, false, 0);
            chatmenu::add_row(menu, 110, "", "", true, 0);
            if selection {
                add_icon_row(
                    menu,
                    COPY_SELECTION,
                    "Copy selection",
                    MenuIcon::Copy,
                    false,
                    0,
                );
            }
            add_icon_row(menu, COPY_TARGET, "Copy link", MenuIcon::Copy, false, 0);
            if curl.is_some() {
                add_icon_row(
                    menu,
                    SAVE_LINK,
                    "Save link as…",
                    MenuIcon::Download,
                    false,
                    0,
                );
            }
        });
        match choice {
            OPEN => self.use_document_action(document::Action::OpenLink(url)),
            COPY_TARGET => self.copy_transcript_value(&url),
            COPY_SELECTION => {
                SendMessageW(self.output, WM_COPY, 0, 0);
            }
            SAVE_LINK => {
                if let Some(curl) = curl {
                    self.save_transcript_link(url, curl);
                }
            }
            _ => {}
        }
    }

    unsafe fn copy_transcript_value(&self, value: &str) {
        if !chatmenu::copy(self.w, value) {
            self.info("Clipboard unavailable.");
        }
    }

    fn save_transcript_link(&self, url: String, curl: PathBuf) {
        let target = match workspace::save_download(self.w, &suggested_name(&url)) {
            Ok(Some(path)) => PathBuf::from(path),
            Ok(None) => return,
            Err(error) => {
                self.info(&format!("Could not choose where to save the link. {error}"));
                return;
            }
        };
        let Ok(id) = (unsafe { windows::Win32::System::Com::CoCreateGuid() }) else {
            self.info("Could not start the download.");
            return;
        };
        let temporary = target.with_file_name(format!(".lite-download-{id:?}.part"));
        let window = self.w;
        self.info("Downloading link…");
        std::thread::spawn(move || {
            let created = std::fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&temporary);
            let Ok(file) = created else {
                unsafe {
                    PostMessageW(window, DOWNLOAD_DONE, 0, 0);
                }
                return;
            };
            drop(file);
            let downloaded = Command::new(curl)
                .creation_flags(0x08000000)
                .args([
                    "-q",
                    "--fail",
                    "--silent",
                    "--location",
                    "--max-time",
                    "300",
                    "--proto",
                    "=http,https",
                    "--proto-redir",
                    "=http,https",
                    "--output",
                ])
                .arg(&temporary)
                .arg("--")
                .arg(url)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|status| status.success());
            let success = downloaded && {
                let mut zone = temporary.as_os_str().to_os_string();
                zone.push(":Zone.Identifier");
                let _ = std::fs::write(PathBuf::from(zone), b"[ZoneTransfer]\r\nZoneId=3\r\n");
                std::fs::rename(&temporary, &target).is_ok()
            };
            if !success {
                let _ = std::fs::remove_file(&temporary);
            }
            unsafe {
                PostMessageW(window, DOWNLOAD_DONE, success as usize, 0);
            }
        });
    }
}

unsafe fn has_selection(edit: H) -> bool {
    let mut range = [0i32; 2];
    SendMessageW(edit, WM_USER + 52, 0, range.as_mut_ptr() as isize);
    range[0] != range[1]
}

fn curl_program() -> Option<PathBuf> {
    let root = PathBuf::from(std::env::var_os("SystemRoot")?);
    let executable = root.join(r"System32\curl.exe");
    (executable.is_absolute() && executable.is_file()).then_some(executable)
}

fn suggested_name(url: &str) -> String {
    let Some((_, end)) = url.split_once("://") else {
        return "download".into();
    };
    let rest = end.split(['?', '#']).next().unwrap_or_default();
    let Some((_, path)) = rest.split_once('/') else {
        return "download".into();
    };
    let name: String = path
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .chars()
        .take(150)
        .map(|ch| {
            if ch.is_control() || matches!(ch, '\\' | ':' | '"' | '<' | '>' | '|' | '*' | '?') {
                '_'
            } else {
                ch
            }
        })
        .collect();
    let name = name.trim_matches([' ', '.']);
    if name.is_empty() {
        "download".into()
    } else {
        name.to_string()
    }
}

#[cfg(test)]
#[test]
fn suggestions_take_filenames_from_the_url_path() {
    assert_eq!(
        suggested_name("https://example.com/folder/guide.txt?x=2"),
        "guide.txt"
    );
    assert_eq!(suggested_name("https://example.com"), "download");
    assert_eq!(suggested_name("https://example.com/#target"), "download");
    assert_eq!(suggested_name("https://example.com/folder/.."), "download");
}
