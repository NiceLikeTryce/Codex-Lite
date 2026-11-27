use super::*;
use crate::appearance::MenuIcon;
use crate::form::{self, Field};
use std::{os::windows::process::CommandExt, path::PathBuf};
#[derive(Default, Clone)]
pub struct Draft {
    pub plan: bool,
    pub set_plan: bool,
    pub permission: String,
    pub items: Vec<(String, Value)>,
    pub goal: String,
}
#[derive(Default)]
pub struct Extras {
    pub draft: Draft,
    drafts: HashMap<String, Draft>,
    pub permissions: Vec<String>,
    pub scheduled_window: bool,
    pub configured: String,
}
impl Extras {
    pub fn draft_snapshot(&self, chat: &str) -> Value {
        let entries = self
            .drafts
            .iter()
            .filter(|(id, _)| id.as_str() != chat)
            .map(|(id, draft)| (id.as_str(), draft))
            .chain([(chat, &self.draft)]);
        Value::Object(
            entries
                .filter(|(_, draft)| {
                    !draft.items.is_empty() || !draft.goal.is_empty() || draft.set_plan
                })
                .map(|(id, draft)| {
                    (
                        id.to_owned(),
                        json!({
                            "items": draft.items,
                            "goal": draft.goal,
                            "plan": draft.plan,
                            "setPlan": draft.set_plan,
                        }),
                    )
                })
                .collect(),
        )
    }

    pub fn restore_drafts(&mut self, entries: Value) {
        let Value::Object(entries) = entries else {
            return;
        };
        self.drafts = entries
            .into_iter()
            .filter(|(id, draft)| draft.is_object() && (id.is_empty() || schedule::valid_id(id)))
            .map(|(id, mut value)| {
                let draft = Draft {
                    items: serde_json::from_value(value["items"].take()).unwrap_or_default(),
                    goal: strv(&value, "goal").to_owned(),
                    plan: value["plan"] == true,
                    set_plan: value["setPlan"] == true,
                    ..Draft::default()
                };
                (id, draft)
            })
            .collect();
        self.draft = self.drafts.remove("").unwrap_or_default();
    }

    pub fn switch_chat(&mut self, old: &str, new: &str) {
        self.drafts
            .insert(old.into(), std::mem::take(&mut self.draft));
        self.draft = self.drafts.remove(new).unwrap_or_default();
    }
    pub fn sent(&mut self) {
        self.draft.items.clear();
    }
}
unsafe fn pick(app: &App, which: H, rows: &[(usize, String, bool)]) -> usize {
    let flags = if which == app.heading {
        0
    } else {
        TPM_BOTTOMALIGN
    };
    chatmenu::themed_popup(app.w, which, flags, |menu| {
        for (id, name, checked) in rows {
            let glyph = if *checked { "✓" } else { "" };
            chatmenu::add_row(menu, *id, name, glyph, false, 0);
        }
    })
}
impl App {
    pub fn attach(&mut self, name: String, item: Value) {
        if !self.extra.draft.items.iter().any(|(_, v)| v == &item) {
            self.extra.draft.items.push((name, item));
        }
        self.info(&format!("{} attached", self.extra.draft.items.len()));
    }
    fn path_attachment(&mut self, p: PathBuf) {
        let name = p
            .file_name()
            .unwrap_or(p.as_os_str())
            .to_string_lossy()
            .into_owned();
        let image = p.is_file()
            && p.extension().is_some_and(|e| {
                matches!(
                    e.to_string_lossy().to_lowercase().as_str(),
                    "png" | "jpg" | "jpeg" | "webp" | "gif"
                )
            });
        self.attach(name,if image{json!({"type":"localImage","path":p})}else{json!({"type":"text","text":format!("Attached local path: {}",p.display()),"text_elements":[]})});
    }
    pub unsafe fn plus_menu(&mut self) {
        let rows = [
            "Files",
            "Folder",
            if self.server.antigravity { "Antigravity chats" } else { "Codex chats" },
            "ChatGPT conversation link",
            "Pages",
            "Sites",
            "Apps",
            "Plugins",
            "Skills",
            "Sketch",
            "Goal",
            "Plan mode",
            "App access level",
            "Workspace folder",
            "Manage attachments",
            "Attach a window",
            "Browser",
        ];
        let cmd =
            chatmenu::themed_popup(self.w, self.btn(PLUS), TPM_BOTTOMALIGN, |menu| {
                let queued = self.queued_count();
                if self.can_follow_up() {
                    let action = if !self.server.antigravity && theme::workflow(|settings| settings.steer_followups) {
                        "Send follow-up to this turn"
                    } else {
                        "Queue follow-up for next turn"
                    };
                    chatmenu::add_row(menu, 30, action, "↑", false, 0);
                }
                if queued != 0 {
                    chatmenu::add_row(
                        menu,
                        31,
                        &format!("Queued follow-ups ({queued})"),
                        "≡",
                        false,
                        0,
                    );
                    if !self.busy && !self.loading {
                        chatmenu::add_row(menu, 32, "Send next queued follow-up", "↑", false, 0);
                    }
                }
                if queued != 0 || self.can_follow_up() {
                    chatmenu::add_row(menu, 2230, "", "", true, 0);
                }
                for (index, label) in rows.into_iter().enumerate() {
                    let id = index + 1;
                    if self.server.antigravity && matches!(id, 4..=9 | 11 | 13) {
                        continue;
                    }
                    if matches!(id, 5 | 11 | 15) {
                        chatmenu::add_row(menu, 2200 + id, "", "", true, 0);
                    }
                    let icon = match id {
                        1 | 2 => MenuIcon::Glyph("▱"),
                        3 => MenuIcon::Chat,
                        4 => MenuIcon::Link,
                        10 => MenuIcon::Glyph("✎"),
                        11 => MenuIcon::Glyph("◎"),
                        12 => MenuIcon::Glyph(if self.extra.draft.plan { "✓" } else { "✎" }),
                        14 => MenuIcon::Folder,
                        16 => MenuIcon::Glyph("↗"),
                        _ => MenuIcon::Glyph(""),
                    };
                    chatmenu::add_icon_row(menu, id, label, icon, false, 0);
                }
            });
        match cmd {
            17 => {
                browser::open(self.w, self.font);
                self.resize();
            }
            30 => self.send(),
            31 => self.manage_followups(),
            32 => self.resume_follow_up(),
            1 => match workspace::pick_files(self.w) {
                Ok(paths) => {
                    for path in paths {
                        self.path_attachment(path.into());
                    }
                }
                Err(error) => self.info(&format!("File picker: {error}")),
            },
            14 => self.choose_workspace(),
            2 => match workspace::pick(self.w, "", "Attach folder") {
                Ok(Some(path)) => self.path_attachment(path.into()),
                Err(e) => self.info(&e.to_string()),
                _ => {}
            },
            3 => {
                let rows = self
                    .rows
                    .iter()
                    .enumerate()
                    .map(|(i, r)| (i + 1, r.1.clone(), false))
                    .collect::<Vec<_>>();
                let n = pick(self, self.btn(PLUS), &rows);
                if let Some(row) = n.checked_sub(1).and_then(|i| self.rows.get(i)).cloned() {
                    self.req(
                        Pending::AttachChat(self.selected.clone(), row.1),
                        "thread/read",
                        json!({"threadId":row.0,"includeTurns":true}),
                    );
                }
            }
            5 | 6 if !self.selected.is_empty() => {
                self.info("Loading library…");
                let id = self.selected.clone();
                if self.resumed {
                    self.library_read(id, cmd)
                } else {
                    self.req(
                        Pending::LibraryConnect(id.clone(), cmd),
                        "thread/resume",
                        json!({"threadId":id,"excludeTurns":true}),
                    );
                }
            }
            4..=6 => {
                let name = match cmd {
                    4 => "ChatGPT conversation",
                    5 => "Page",
                    _ => "Site",
                };
                if let Some(v) = form::show(
                    self.w,
                    &format!("Attach {name}"),
                    vec![Field::text("Link", "")],
                ) {
                    if v[0].starts_with("https://") {
                        self.attach(name.into(),json!({"type":"text","text":format!("Attached {name}: {}",v[0]),"text_elements":[]}))
                    } else {
                        self.info("Enter an HTTPS link.")
                    }
                }
            }
            7 | 8 | 9 => {
                self.info("Loading available options…");
                let (p, m, v) = match cmd {
                    7 => (Pending::Apps, "app/list", json!({"limit":100})),
                    8 => (Pending::Plugins, "plugin/list", json!({})),
                    _ => (
                        Pending::Skills,
                        "skills/list",
                        json!({"cwds":[self.workspace]}),
                    ),
                };
                self.req(p, m, v);
            }
            10 | 16 => {
                let shell = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_default())
                    .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
                if let Ok(dir) = paths::data_dir() {
                    match std::process::Command::new(shell)
                        .args(["-STA", "-NoProfile", "-Command", include_str!("sketch.ps1")])
                        .env("CODEX_LITE_STORAGE", dir)
                        .env("CODEX_LITE_CAPTURE", if cmd == 16 { "1" } else { "0" })
                        .creation_flags(0x08000000)
                        .output()
                    {
                        Ok(out) if out.status.success() => {
                            let p = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
                            if p.is_file() {
                                self.path_attachment(p)
                            }
                        }
                        _ => self.info("Sketch window could not open."),
                    }
                }
            }
            11 => {
                if let Some(v) = form::show(
                    self.w,
                    "Set a goal",
                    vec![Field {
                        multiline: true,
                        ..Field::text("Objective", &self.extra.draft.goal)
                    }],
                ) {
                    let goal = v[0].trim();
                    if !goal.is_empty() {
                        if self.selected.is_empty() {
                            self.extra.draft.goal = goal.into();
                            self.info("Goal ready for the first message")
                        } else {
                            self.req(
                                Pending::Goal,
                                "thread/goal/set",
                                json!({"threadId":self.selected,"origin":"user","objective":goal}),
                            );
                        }
                    }
                }
            }
            12 => {
                self.extra.draft.set_plan = true;
                self.extra.draft.plan = !self.extra.draft.plan;
                self.info(if self.extra.draft.plan {
                    "Plan mode on"
                } else {
                    "Plan mode off"
                });
            }
            13 => {
                let mut list = vec![(
                    1,
                    "Use configured access".into(),
                    self.extra.draft.permission.is_empty(),
                )];
                for (i, id) in self.extra.permissions.iter().enumerate() {
                    list.push((
                        i + 2,
                        match id.as_str() {
                            ":read-only" => "Read only",
                            ":workspace" => "Workspace",
                            ":danger-full-access" => "Full access",
                            _ => id,
                        }
                        .into(),
                        *id == self.extra.draft.permission,
                    ));
                }
                let n = pick(self, self.btn(PLUS), &list);
                if n == 1 {
                    self.extra.draft.permission = self.extra.configured.clone()
                } else if let Some(id) =
                    n.checked_sub(2).and_then(|i| self.extra.permissions.get(i))
                {
                    self.extra.draft.permission = id.clone();
                }
            }
            15 => self.manage_attachments(),
            _ => {}
        }
    }
    pub unsafe fn manage_attachments(&mut self) {
        let list = self
            .extra
            .draft
            .items
            .iter()
            .enumerate()
            .map(|(i, (n, _))| (i + 1, format!("Remove {n}"), false))
            .collect::<Vec<_>>();
        if list.is_empty() {
            self.info("No attachments")
        } else if let Some(i) = pick(self, self.btn(PLUS), &list).checked_sub(1) {
            self.extra.draft.items.remove(i);
        }
    }
    fn library_read(&mut self, id: String, cmd: usize) {
        self.req(Pending::Library(id.clone(),cmd),"mcpServer/tool/call",json!({"threadId":id,"server":"codex_apps","tool":if cmd==5{"chatgpt_space.list_pages"}else{"sites.list_sites"},"arguments":{"limit":50}}));
    }
    pub fn extra_result(&mut self, p: Pending, v: &Value) {
        match p {
            Pending::LibraryConnect(id, cmd) if self.selected == id => self.library_read(id, cmd),
            Pending::Library(id, cmd) if self.selected == id => {
                let mut rows = vec![];
                for entry in entries(&v["structuredContent"]["items"]) {
                    let name = strv(entry, "title");
                    let path = ["url", "canonicalUrl", "expected_url", "deployed_url", "id"]
                        .into_iter()
                        .find_map(|k| entry[k].as_str().filter(|s| !s.is_empty()))
                        .unwrap_or("");
                    if !path.is_empty() {
                        rows.push((name.to_owned(), path.to_owned()))
                    }
                }
                let mut menu = vec![(1, "Paste a link…".to_owned(), false)];
                menu.extend(
                    rows.iter()
                        .enumerate()
                        .map(|(i, r)| (i + 2, r.0.clone(), false)),
                );
                let n = unsafe { pick(self, self.btn(PLUS), &menu) };
                let name = if cmd == 5 { "Page" } else { "Site" };
                let selected = if n == 1 {
                    form::show(self.w, "Attach link", vec![Field::text(name, "")]).and_then(|v| {
                        v[0].starts_with("https://")
                            .then(|| (name.to_string(), v[0].clone()))
                    })
                } else {
                    n.checked_sub(2).and_then(|i| rows.get(i)).cloned()
                };
                if let Some((title, path)) = selected {
                    self.attach(title.clone(),json!({"type":"text","text":format!("Attached {name} {title}: {path}"),"text_elements":[]}))
                }
            }
            Pending::ConnectorList(id) if id == self.selected => {
                let mut names = std::collections::BTreeSet::new();
                for server in entries(&v["data"]) {
                    if let Some(tools) = server["tools"].as_object() {
                        for k in tools.keys() {
                            if let Some((name, _)) = k.split_once('.') {
                                names.insert(name.to_owned());
                            }
                        }
                    }
                }
                let list = names.into_iter().collect::<Vec<_>>();
                if list.is_empty() {
                    self.info("No available connectors");
                    return;
                }
                let rows = list
                    .iter()
                    .enumerate()
                    .map(|(i, n)| (i + 1, n.clone(), false))
                    .collect::<Vec<_>>();
                let n = unsafe { pick(self, self.btn(PLUS), &rows) };
                if let Some(name) = n.checked_sub(1).and_then(|i| list.get(i)) {
                    self.attach(name.clone(),json!({"type":"text","text":format!("Use the connected {name} app for this request."),"text_elements":[]}));
                }
            }
            Pending::Projects(Some(id)) if id == self.selected => {
                let mut projects = vec![(String::new(), "No project".to_owned())];
                projects.extend(
                    entries(&v["data"]).map(|r| (strv(r, "id").into(), strv(r, "name").into())),
                );
                let rows = projects
                    .iter()
                    .enumerate()
                    .map(|(i, (_, n))| (i + 1, n.clone(), false))
                    .collect::<Vec<_>>();
                let n = unsafe { pick(self, self.heading, &rows) };
                if let Some(project) = n.checked_sub(1).and_then(|i| projects.get(i)) {
                    self.req(
                        Pending::ProjectMoved,
                        "thread/metadata/update",
                        json!({"threadId":id,"projectId":project.0}),
                    );
                }
            }
            Pending::ProjectMoved => {
                self.info("Project updated");
                self.refresh(false);
            }
            Pending::Goal => self.info("Goal saved"),
            Pending::Permissions => {
                self.extra.permissions = entries(&v["data"])
                    .filter(|r| r["allowed"] == true)
                    .map(|r| strv(r, "id").into())
                    .collect()
            }
            Pending::AttachChat(id, title) if id == self.selected => {
                let history = History::load(&v["thread"]);
                let s = history
                    .messages
                    .iter()
                    .map(|(_, who, msg)| format!("{who}: {msg}"))
                    .collect::<Vec<_>>()
                    .join("\n\n");
                self.attach(title.clone(),json!({"type":"text","text":format!("Attached chat {title}:\n{s}"),"text_elements":[]}));
            }
            Pending::Apps | Pending::Plugins | Pending::Skills => {
                let mut items = vec![];
                match p {
                    Pending::Apps => {
                        for a in entries(&v["data"])
                            .filter(|a| a["isAccessible"] == true && a["isEnabled"] == true)
                        {
                            items.push((
                                strv(a, "name").to_owned(),
                                "mention",
                                format!("app://{}", strv(a, "id")),
                            ));
                        }
                    }
                    Pending::Plugins => {
                        for market in entries(&v["marketplaces"]) {
                            for pl in entries(&market["plugins"])
                                .filter(|r| r["enabled"] == true && r["installed"] == true)
                            {
                                items.push((
                                    pl["interface"]["displayName"]
                                        .as_str()
                                        .unwrap_or(strv(pl, "name"))
                                        .into(),
                                    "mention",
                                    format!("plugin://{}", strv(pl, "id")),
                                ));
                            }
                        }
                    }
                    _ => {
                        for group in entries(&v["data"]) {
                            for sk in entries(&group["skills"]).filter(|r| r["enabled"] == true) {
                                items.push((
                                    strv(sk, "name").into(),
                                    "skill",
                                    strv(sk, "path").into(),
                                ));
                            }
                        }
                    }
                }
                items.sort();
                if items.is_empty() {
                    self.info("No available entries");
                    return;
                }
                let rows = items
                    .iter()
                    .enumerate()
                    .map(|(i, (n, _, _))| (i + 1, n.clone(), false))
                    .collect::<Vec<_>>();
                let n = unsafe { pick(self, self.btn(PLUS), &rows) };
                if let Some((name, kind, path)) = n.checked_sub(1).and_then(|i| items.get(i)) {
                    self.attach(name.clone(), json!({"type":kind,"name":name,"path":path}));
                }
            }
            _ => {}
        }
    }
}
