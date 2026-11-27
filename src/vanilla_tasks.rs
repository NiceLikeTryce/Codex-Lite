//! Edit the existing file-backed automations used by the Codex desktop scheduler.
use super::*;
use crate::form::{self, Field};
use std::{
    fs,
    io::{self, Write},
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};
use toml_edit::{value, DocumentMut};
use windows::{
    core::{HSTRING, PCWSTR},
    Win32::Storage::FileSystem::{ReplaceFileW, REPLACE_FILE_FLAGS},
};

struct Task {
    path: PathBuf,
    source: String,
    doc: DocumentMut,
}
impl Task {
    fn field(&self, key: &str) -> &str {
        self.doc.get(key).and_then(|v| v.as_str()).unwrap_or("")
    }
    fn active(&self) -> bool {
        self.field("status") == "ACTIVE"
    }
    fn save(&self, name: &str, prompt: &str, status: &str, rule: &str) -> io::Result<bool> {
        if name.trim().is_empty() || prompt.trim().is_empty() {
            return Err(io::Error::other("Enter a task name and instructions."));
        }
        let normalized = prompt.replace("\r\n", "\n");
        let mut doc = self.doc.clone();
        if self.field("name") != name {
            doc["name"] = value(name)
        }
        if self.field("prompt").replace("\r\n", "\n") != normalized {
            doc["prompt"] = value(normalized);
            doc.remove("model_prompt_sha256");
        }
        if status != self.field("status") {
            doc["status"] = value(status);
        }
        if rule != self.field("rrule") {
            doc["rrule"] = value(rule);
        }
        if doc.to_string() == self.doc.to_string() {
            return Ok(false);
        }
        let ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_millis() as i64;
        doc["updated_at"] = value(
            ms.max(
                self.doc
                    .get("updated_at")
                    .and_then(|v| v.as_integer())
                    .unwrap_or(0)
                    .saturating_add(1),
            ),
        );
        let tmp = self
            .path
            .with_file_name(format!(".lite-edit-{}-{ms}.tmp", std::process::id()));
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        let result = (|| {
            f.write_all(doc.to_string().as_bytes())?;
            f.sync_all()?;
            drop(f);
            if fs::read_to_string(&self.path)? != self.source {
                return Err(io::Error::other(
                    "This task changed while it was open. Reopen it to edit the latest version.",
                ));
            }
            // Replace only an existing task. If Codex removed or migrated it, never recreate it.
            unsafe {
                ReplaceFileW(
                    &HSTRING::from(self.path.as_os_str()),
                    &HSTRING::from(tmp.as_os_str()),
                    PCWSTR::null(),
                    REPLACE_FILE_FLAGS(0),
                    None,
                    None,
                )
            }
            .map_err(io::Error::other)?;
            Ok(true)
        })();
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        result
    }
}
fn list(root: &Path) -> io::Result<Vec<Task>> {
    let mut tasks = vec![];
    let dirs = match fs::read_dir(root) {
        Ok(v) => v,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(tasks),
        Err(e) => return Err(e),
    };
    for entry in dirs {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let path = entry.path().join("automation.toml");
        let source = match fs::read_to_string(&path) {
            Ok(v) => v,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        let doc = source.parse::<DocumentMut>().map_err(io::Error::other)?;
        let t = Task { path, source, doc };
        if t.field("id") == entry.file_name().to_string_lossy()
            && matches!(t.field("status"), "ACTIVE" | "PAUSED" | "DISABLED")
            && t.doc
                .get("version")
                .and_then(|i| i.as_integer())
                .unwrap_or(1)
                == 1
        {
            tasks.push(t)
        }
    }
    tasks.sort_by_key(|t| t.field("name").to_lowercase());
    Ok(tasks)
}
fn timing(rule: &str) -> (String, String, String) {
    let values: HashMap<_, _> = rule
        .trim_start_matches("RRULE:")
        .split(';')
        .filter_map(|p| p.split_once('='))
        .collect();
    let get = |k: &str, default: &str| {
        values
            .get(k)
            .map(|v| v.to_string())
            .unwrap_or_else(|| default.into())
    };
    let n = get("INTERVAL", "1");
    let hour = get("BYHOUR", "9");
    let min = get("BYMINUTE", "0");
    let time = format!(
        "{:02}:{:02}",
        hour.parse::<u8>().unwrap_or(9),
        min.parse::<u8>().unwrap_or(0)
    );
    let simple = values
        .keys()
        .all(|k| matches!(*k, "FREQ" | "INTERVAL" | "BYHOUR" | "BYMINUTE"));
    let desc = if simple {
        match get("FREQ", "").as_str() {
            "MINUTELY" => format!("Every {n} min"),
            "HOURLY" => format!("Every {n} hr at :{:02}", min.parse::<u8>().unwrap_or(0)),
            "DAILY" => format!("Every {n} day(s) at {time}"),
            _ => "Custom schedule".into(),
        }
    } else {
        "Custom schedule".into()
    };
    (format!("Keep current timing — {desc}"), n, time)
}
fn changed_rule(mode: &str, count: &str, at: &str) -> io::Result<String> {
    let n = count
        .trim()
        .parse::<u32>()
        .ok()
        .filter(|v| *v > 0)
        .ok_or_else(|| io::Error::other("Enter a positive repeat interval."))?;
    if mode == "Minutes" {
        return Ok(format!("FREQ=MINUTELY;INTERVAL={n}"));
    }
    let (h, m) = at
        .trim()
        .split_once(':')
        .and_then(|(h, m)| Some((h.parse::<u8>().ok()?, m.parse::<u8>().ok()?)))
        .filter(|(h, m)| *h < 24 && *m < 60)
        .ok_or_else(|| io::Error::other("Enter a local time, for example 09:30."))?;
    Ok(if mode == "Hours" {
        format!("FREQ=HOURLY;INTERVAL={n};BYMINUTE={m}")
    } else {
        format!("FREQ=DAILY;INTERVAL={n};BYHOUR={h};BYMINUTE={m}")
    })
}
fn notice(w: H, msg: &str) {
    form::message(w, msg, "Codex scheduled tasks", MB_OK);
}
fn edit_task(w: H, t: &Task) -> io::Result<()> {
    let (keep, count, time) = timing(t.field("rrule"));
    let repeats = [keep.as_str(), "Minutes", "Hours", "Days"];
    let mut draft = vec![
        t.field("name").into(),
        t.field("prompt")
            .replace("\r\n", "\n")
            .replace('\n', "\r\n"),
        if t.active() {
            "Active".into()
        } else {
            "Paused".into()
        },
        keep.clone(),
        count,
        time,
    ];
    loop {
        let Some(v) = form::show(
            w,
            "Edit scheduled task",
            vec![
                Field::text("Name", &draft[0]),
                Field {
                    multiline: true,
                    ..Field::text("Instructions", &draft[1])
                },
                Field {
                    choices: &["Active", "Paused"],
                    ..Field::text("Status", &draft[2])
                },
                Field {
                    choices: &repeats,
                    ..Field::text("Repeat", &draft[3])
                },
                Field::text("Interval when changing timing", &draft[4]),
                Field::text("Local time (hourly uses the minutes)", &draft[5]),
            ],
        ) else {
            return Ok(());
        };
        draft = v;
        let status = if draft[2] == "Active" {
            "ACTIVE"
        } else if t.field("status") == "DISABLED" {
            "DISABLED"
        } else {
            "PAUSED"
        };
        let rule = if draft[3] == keep {
            t.field("rrule").to_owned()
        } else {
            match changed_rule(&draft[3], &draft[4], &draft[5]) {
                Ok(v) => v,
                Err(e) => {
                    notice(w, &e.to_string());
                    continue;
                }
            }
        };
        if draft[0].trim().is_empty() || draft[1].trim().is_empty() {
            notice(w, "Enter a task name and instructions.");
            continue;
        }
        if t.save(draft[0].trim(), &draft[1], status, &rule)? {
            notice(w, "Saved the existing Codex schedule.");
        }
        return Ok(());
    }
}
const FILTER: usize = 401;
const TASK_LIST: usize = 402;
const DETAIL: usize = 403;
const EDIT: usize = 404;
const PAUSE: usize = 405;
const NEW_TASK: usize = 406;
pub const OPEN: u32 = WM_APP + 89;

enum Entry {
    Codex(Task),
    Lite(String, Value),
}
impl Entry {
    fn id(&self) -> &str {
        match self {
            Self::Codex(task) => task.field("id"),
            Self::Lite(id, _) => id,
        }
    }
    fn name(&self) -> &str {
        match self {
            Self::Codex(task) => task.field("name"),
            Self::Lite(id, data) => data["name"]
                .as_str()
                .filter(|name| !name.is_empty())
                .unwrap_or(id),
        }
    }
    fn active(&self) -> bool {
        match self {
            Self::Codex(task) => task.active(),
            Self::Lite(_, data) => data["status"] == "Active",
        }
    }
    fn thread(&self) -> &str {
        match self {
            Self::Codex(task) => task.field("target_thread_id"),
            Self::Lite(id, data) if data.get("threadId").is_none() => id,
            Self::Lite(_, data) => strv(data, "threadId"),
        }
    }
    fn detail(&self) -> String {
        let (when, path, prompt) = match self {
            Self::Codex(task) => {
                let (timing, _, _) = timing(task.field("rrule"));
                let when = timing
                    .split_once(" — ")
                    .map_or(timing.as_str(), |(_, rule)| rule)
                    .to_owned();
                let path = task
                    .doc
                    .get("cwds")
                    .and_then(|value| value.as_array())
                    .and_then(|paths| paths.get(0))
                    .and_then(|value| value.as_str())
                    .unwrap_or("");
                (when, path, task.field("prompt"))
            }
            Self::Lite(_, data) => {
                let when = format!("{} · {} local", strv(data, "cadence"), strv(data, "time"));
                (when, strv(data, "workspace"), strv(data, "prompt"))
            }
        };
        let context = if !self.thread().is_empty() {
            " · Existing chat".to_owned()
        } else if !path.is_empty() {
            format!(" · {}", footer::compact(path))
        } else {
            String::new()
        };
        let prompt: String = prompt
            .split_whitespace()
            .take(180)
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(180)
            .collect();
        format!("{when}{context}\r\n{prompt}")
    }
}

fn all_tasks(root: &Path) -> (Vec<Entry>, Vec<String>) {
    let mut results = Vec::new();
    let mut errors = Vec::new();
    match list(root) {
        Ok(tasks) => results.extend(tasks.into_iter().map(Entry::Codex)),
        Err(error) => errors.push(format!("Could not read Codex tasks: {error}")),
    }
    match schedule::registered() {
        Ok(tasks) => results.extend(tasks.into_iter().map(|(id, data)| Entry::Lite(id, data))),
        Err(error) => errors.push(format!("Could not read Lite tasks: {error}")),
    }
    results.sort_by_key(|task| task.name().to_lowercase());
    (results, errors)
}

const FILTER_CHOICES: [&str; 3] = ["All tasks", "Active", "Paused"];

struct Manager {
    root: PathBuf,
    tasks: Vec<Entry>,
    visible: Vec<usize>,
    selected: String,
    preferred: String,
    workspace: String,
    filter: usize,
}
impl Manager {
    unsafe fn populate(&mut self, window: H) {
        let list = GetDlgItem(window, TASK_LIST as i32);
        SendMessageW(list, LB_RESETCONTENT, 0, 0);
        self.visible.clear();
        for (index, task) in self.tasks.iter().enumerate() {
            if self.filter == 1 && !task.active() || self.filter == 2 && task.active() {
                continue;
            }
            let status = if task.active() { "Active" } else { "Paused" };
            let source = if matches!(task, Entry::Lite(..)) {
                "Lite"
            } else {
                "Codex"
            };
            let caption = format!("{}  ·  {status}  ·  {source}", task.name());
            let row = SendMessageW(list, LB_ADDSTRING, 0, wide(&caption).as_ptr() as isize);
            if row >= 0 {
                self.visible.push(index);
                if task.id() == self.selected {
                    SendMessageW(list, LB_SETCURSEL, row as usize, 0);
                }
            }
        }
        if !self.visible.is_empty() && SendMessageW(list, LB_GETCURSEL, 0, 0) < 0 {
            SendMessageW(list, LB_SETCURSEL, 0, 0);
        }
        self.update_selection(window);
    }

    unsafe fn current(&self, window: H) -> Option<&Entry> {
        let row = SendDlgItemMessageW(window, TASK_LIST as i32, LB_GETCURSEL, 0, 0) as usize;
        self.visible
            .get(row)
            .and_then(|&index| self.tasks.get(index))
    }

    unsafe fn update_selection(&mut self, window: H) {
        let task = self.current(window);
        let enabled = task.is_some();
        let mut caption = "No scheduled tasks in this view.".to_owned();
        let mut toggle = "Pause";
        if let Some(task) = task {
            caption = task.detail();
            toggle = if task.active() { "Pause" } else { "Resume" };
            self.selected = task.id().into();
        }
        set(GetDlgItem(window, DETAIL as i32), &caption);
        set(GetDlgItem(window, PAUSE as i32), toggle);
        EnableWindow(GetDlgItem(window, EDIT as i32), enabled as i32);
        EnableWindow(GetDlgItem(window, PAUSE as i32), enabled as i32);
    }

    unsafe fn edit_or_toggle(&mut self, window: H, toggle: bool) {
        let Some(task) = self.current(window) else {
            return;
        };
        let result = match task {
            Entry::Codex(task) if toggle => {
                let status = if task.active() { "PAUSED" } else { "ACTIVE" };
                task.save(
                    task.field("name"),
                    task.field("prompt"),
                    status,
                    task.field("rrule"),
                )
                .map(|_| ())
            }
            Entry::Codex(task) => edit_task(window, task),
            Entry::Lite(id, _) if toggle => {
                schedule::request(id, "toggle", json!({"enabled":!task.active()})).map(|_| ())
            }
            Entry::Lite(id, data) => {
                schedule::edit_local(window, Some((id, data)), &self.preferred, &self.workspace)
                    .map(|_| ())
            }
        };
        if let Err(error) = result {
            notice(window, &error.to_string());
        }
        self.reload(window);
    }

    unsafe fn create(&mut self, window: H) {
        match schedule::edit_local(window, None, &self.preferred, &self.workspace) {
            Ok(Some(id)) => {
                self.selected = id;
                SendDlgItemMessageW(window, FILTER as i32, CB_SETCURSEL, 0, 0);
                self.reload(window);
            }
            Ok(None) => {}
            Err(error) => notice(window, &error.to_string()),
        }
    }

    unsafe fn reload(&mut self, window: H) {
        let (tasks, errors) = all_tasks(&self.root);
        self.tasks = tasks;
        self.populate(window);
        if !errors.is_empty() {
            notice(window, &errors.join("\r\n"));
        }
    }
}

unsafe extern "system" fn manager_proc(window: H, message: u32, wp: usize, lp: isize) -> isize {
    if matches!(message, WM_SETTINGCHANGE | WM_THEMECHANGED) {
        appearance::refresh_popup(window);
    }
    if message == WM_INITDIALOG {
        SetWindowLongPtrW(window, GWLP_USERDATA, lp);
        let font = popup::install(window, "Scheduled tasks");
        let px = |value| popup::px(window, value);
        let top = popup::header(window);
        let make = |class: &str, label: &str, style, id, x, y, w, h| {
            let child = control(window, class, label, style, id, font);
            MoveWindow(child, px(x), top + px(y), px(w), px(h), 1);
            child
        };
        let filter = make(
            "BUTTON",
            FILTER_CHOICES[0],
            WS_TABSTOP | BS_OWNERDRAW as u32,
            FILTER,
            20,
            18,
            175,
            36,
        );
        appearance::install_hover(filter);
        let list = make(
            "LISTBOX",
            "",
            WS_TABSTOP | WS_VSCROLL
                | (LBS_NOTIFY | LBS_HASSTRINGS | LBS_OWNERDRAWFIXED | LBS_NOINTEGRALHEIGHT) as u32,
            TASK_LIST,
            20,
            60,
            494,
            223,
        );
        SendMessageW(list, LB_SETITEMHEIGHT, 0, px(36) as isize);
        make("STATIC", "", options::SS_NOPREFIX | popup::CENTER, DETAIL, 20, 298, 494, 80);
        for (caption, id, x, y, w) in [
            ("New task…", NEW_TASK, 319, 18, 195),
            ("Edit task…", EDIT, 20, 390, 128),
            ("Pause", PAUSE, 159, 390, 115),
            ("Done", IDCANCEL as usize, 414, 390, 100),
        ] {
            appearance::install_hover(make(
                "BUTTON",
                caption,
                WS_TABSTOP | BS_OWNERDRAW as u32,
                id,
                x,
                y,
                w,
                36,
            ));
        }
        let mut bounds: RECT = zeroed();
        GetWindowRect(GetParent(window), &mut bounds);
        SetWindowPos(
            window,
            0,
            bounds.left + 38,
            bounds.top + 28,
            px(534),
            top + px(445),
            SWP_NOZORDER,
        );
        (*(lp as *mut Manager)).populate(window);
        return 1;
    }
    if matches!(
        message,
        WM_CTLCOLORDLG | WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX
    ) {
        return appearance::options_color(wp as isize);
    }
    if message == WM_MEASUREITEM && lp != 0 && chatmenu::measure(window, lp) {
        return 1;
    }
    if message == WM_DRAWITEM && lp != 0 {
        if chatmenu::draw(lp) {
            return 1;
        }
        let item = &*(lp as *const DRAWITEMSTRUCT);
        if item.CtlID as usize == TASK_LIST {
            appearance::draw_popup_list_row(item);
            return 1;
        }
        let style = if item.CtlID as usize == FILTER {
            appearance::SettingsButton::PopupDropdown
        } else {
            appearance::SettingsButton::Action
        };
        appearance::settings_button(item, None, style);
        return 1;
    }
    if message == WM_CLOSE {
        EndDialog(window, 0);
        return 1;
    }
    if message != WM_COMMAND {
        return 0;
    }
    let manager = GetWindowLongPtrW(window, GWLP_USERDATA) as *mut Manager;
    if manager.is_null() {
        return 0;
    }
    let code = (wp >> 16) as u32;
    match wp & 65535 {
        FILTER if code == BN_CLICKED => {
            let button = GetDlgItem(window, FILTER as i32);
            if let Some(choice) = form::choose(window, button, &FILTER_CHOICES) {
                (*manager).filter = choice;
                (*manager).populate(window);
            }
        }
        TASK_LIST if code == LBN_SELCHANGE => (*manager).update_selection(window),
        TASK_LIST if code == LBN_DBLCLK => (*manager).edit_or_toggle(window, false),
        EDIT | PAUSE => (*manager).edit_or_toggle(window, wp & 65535 == PAUSE),
        NEW_TASK => (*manager).create(window),
        id if id == IDCANCEL as usize => {
            EndDialog(window, 0);
        }
        _ => return 0,
    }
    1
}

pub fn manage(w: H, preferred: &str, workspace: &str) {
    let home = std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(|v| PathBuf::from(v).join(".codex")));
    let Some(home) = home else { return };
    let root = home.join("automations");
    let (tasks, errors) = all_tasks(&root);
    if !errors.is_empty() {
        notice(w, &errors.join("\r\n"));
    }
    let selected = tasks
        .iter()
        .find(|task| !preferred.is_empty() && task.thread() == preferred)
        .map_or(String::new(), |task| task.id().into());
    let mut manager = Manager {
        root,
        tasks,
        visible: Vec::new(),
        selected,
        preferred: preferred.into(),
        workspace: workspace.into(),
        filter: 0,
    };
    unsafe {
        DialogBoxIndirectParamW(
            GetModuleHandleW(std::ptr::null()),
            options::TEMPLATE.as_ptr().cast(),
            w,
            Some(manager_proc),
            &mut manager as *mut Manager as isize,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn edits_in_place_preserve_identity_and_reject_stale_edits() {
        let base = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .join(format!("vanilla-schedule-test-{}", std::process::id()));
        let dir = base.join("original");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("automation.toml");
        let original = r#"version = 1
id = "original"
name = "Example"
prompt = "Old instructions"
kind = "heartbeat"
status = "PAUSED"
rrule = "FREQ=HOURLY;INTERVAL=6;BYMINUTE=0"
target_thread_id = "same-chat"
model_prompt_sha256 = "old"
custom = { keep = true }
created_at = 1
updated_at = 2
"#;
        fs::write(&path, original).unwrap();
        let t = list(&base).unwrap().remove(0);
        assert!(!t
            .save("Example", "Old instructions", "PAUSED", t.field("rrule"))
            .unwrap());
        let rule = changed_rule("Minutes", "15", "09:00").unwrap();
        assert!(t
            .save("Updated", "New instructions", "ACTIVE", &rule)
            .unwrap());
        let current = list(&base).unwrap();
        assert_eq!(current.len(), 1);
        let new = &current[0];
        assert_eq!(new.field("id"), "original");
        assert_eq!(new.field("target_thread_id"), "same-chat");
        assert_eq!(new.doc["custom"]["keep"].as_bool(), Some(true));
        assert!(new.doc.get("model_prompt_sha256").is_none());
        assert_eq!(new.field("rrule"), "FREQ=MINUTELY;INTERVAL=15");
        assert!(new.active());
        assert!(t.save("Stale", "X", "PAUSED", &rule).is_err());
        fs::remove_file(path).unwrap();
        assert!(new.save("Missing", "X", "PAUSED", &rule).is_err());
        assert_eq!(list(&base).unwrap().len(), 0);
        fs::remove_dir(dir).unwrap();
        fs::remove_dir(base).unwrap();
    }
}
