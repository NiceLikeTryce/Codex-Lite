//! Adapt the experimental Antigravity window to the chat events used by Codex Lite.
use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use std::{
    fs::{self, OpenOptions},
    io::{self, BufRead, BufReader, Read, Write},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{ChildStdin, ChildStdout, Command, Stdio},
    sync::mpsc::{self, Receiver, SyncSender},
};

pub(super) fn requested() -> bool {
    std::env::args_os().any(|arg| arg == "--antigravity")
}

pub(super) fn executable() -> io::Result<PathBuf> {
    let private = std::env::current_exe()?
        .with_file_name("runtime")
        .join("antigravity")
        .join("agy.exe");
    if private.is_file() {
        return Ok(private);
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let installed = PathBuf::from(local).join("agy/bin/agy.exe");
        if installed.is_file() {
            return Ok(installed);
        }
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .filter(|path| path.is_absolute())
        .map(|path| path.join("agy.exe"))
        .find(|candidate| candidate.is_file())
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "Install Antigravity CLI and sign in with agy acp --login.",
            )
        })
}

enum Input {
    Client(Value),
    Agent(Value),
    Limits(Value),
    Models(Value),
    Closed,
}

pub(super) fn bridge(
    output: ChildStdout,
    mut stdin: ChildStdin,
    requests: Receiver<Value>,
    events: SyncSender<Result<Value, String>>,
    wake: impl Fn() + Send + 'static,
) {
    let (tx, rx) = mpsc::channel();
    let from_client = tx.clone();
    std::thread::spawn(move || {
        for request in requests {
            if from_client.send(Input::Client(request)).is_err() {
                return;
            }
        }
        let _ = from_client.send(Input::Closed);
    });
    let from_work = tx.clone();
    std::thread::spawn(move || {
        for line in BufReader::new(output).lines().map_while(Result::ok) {
            if let Ok(event) = serde_json::from_str(&line) {
                if tx.send(Input::Agent(event)).is_err() {
                    return;
                }
            }
        }
        let _ = tx.send(Input::Closed);
    });
    std::thread::spawn(move || {
        let path = match paths::data_dir() {
            Ok(dir) => dir.join("antigravity-chats.json"),
            Err(error) => {
                let _ = events.send(Err(error.to_string()));
                wake();
                return;
            }
        };
        let mut adapter = Adapter::new(path);
        let mut quota_cache: Option<(std::time::Instant, Value)> = None;
        let mut quota_requests = Vec::new();
        let mut model_cache = None;
        let mut model_requests = Vec::new();
        for input in rx {
            match input {
                Input::Client(value) if value["method"] == "account/rateLimits/read" => {
                    let id = value["id"].clone();
                    if let Some((_, cached)) = quota_cache
                        .as_ref()
                        .filter(|(time, _)| time.elapsed() < std::time::Duration::from_secs(20))
                    {
                        adapter.reply(id, cached.clone());
                    } else {
                        quota_requests.push(id);
                        if quota_requests.len() == 1 {
                            let work = from_work.clone();
                            std::thread::spawn(move || {
                                let result = antigravity_account::read_usage().rate_limits();
                                let _ = work.send(Input::Limits(result));
                            });
                        }
                    }
                }
                Input::Limits(result) => {
                    for id in quota_requests.drain(..) {
                        adapter.reply(id, result.clone());
                    }
                    quota_cache = Some((std::time::Instant::now(), result));
                }
                Input::Client(value)
                    if value["method"] == "model/list"
                        && strv(&value["params"], "threadId").is_empty() =>
                {
                    let id = value["id"].clone();
                    if let Some(cached) = &model_cache {
                        adapter.reply(id, Value::clone(cached));
                    } else {
                        model_requests.push(id);
                        if model_requests.len() == 1 {
                            let work = from_work.clone();
                            std::thread::spawn(move || {
                                let _ = work.send(Input::Models(read_models()));
                            });
                        }
                    }
                }
                Input::Models(result) => {
                    for id in model_requests.drain(..) {
                        adapter.reply(id, result.clone());
                    }
                    if result["data"]
                        .as_array()
                        .is_some_and(|models| !models.is_empty())
                    {
                        model_cache = Some(result);
                    }
                }
                Input::Client(value) => adapter.client(value),
                Input::Agent(value) => adapter.agent(value),
                Input::Closed => break,
            }
            for message in adapter.to_agent.drain(..) {
                if writeln!(stdin, "{message}")
                    .and_then(|_| stdin.flush())
                    .is_err()
                {
                    let _ = events.send(Err("Antigravity CLI disconnected.".into()));
                    wake();
                    return;
                }
            }
            for message in adapter.to_client.drain(..) {
                if events.send(Ok(message)).is_err() {
                    return;
                }
                wake();
            }
        }
        let _ = events.send(Err(
            "Antigravity CLI disconnected. Reopen this window to reconnect.".into(),
        ));
        wake();
    });
}

fn cli_models(list: &str) -> Value {
    let mut models: Vec<Value> = Vec::new();
    for (id, title) in list
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .take(100)
    {
        let (key, effort) = id
            .rsplit_once('-')
            .filter(|(_, effort)| matches!(*effort, "low" | "medium" | "high" | "xhigh" | "max"))
            .unwrap_or((id, ""));
        let key = if id.starts_with("gpt-oss-") { id } else { key };
        let title = if effort.is_empty() || key == id {
            title
        } else {
            title.rsplit_once(" (").map_or(title, |(base, _)| base)
        };
        if key.is_empty() || title.is_empty() {
            continue;
        }
        let index = models
            .iter()
            .position(|model| model["model"] == key)
            .unwrap_or_else(|| {
                let index = models.len();
                models.push(
                    json!({"model":key,"displayName":title,"isDefault":index == 0,
                "supportedReasoningEfforts":[],"defaultReasoningEffort":effort}),
                );
                index
            });
        let model = &mut models[index];
        if !effort.is_empty() && key != id {
            let efforts = model["supportedReasoningEfforts"].as_array_mut().unwrap();
            if !efforts
                .iter()
                .any(|choice| choice["reasoningEffort"] == effort)
            {
                efforts.push(json!({"reasoningEffort":effort}));
            }
        }
    }
    json!({"data":models})
}

fn read_models() -> Value {
    executable()
        .and_then(|exe| {
            Command::new(exe)
                .arg("models")
                .stdin(Stdio::null())
                .creation_flags(0x08000000)
                .output()
        })
        .ok()
        .filter(|result| result.status.success())
        .map(|result| cli_models(&String::from_utf8_lossy(&result.stdout)))
        .unwrap_or_else(|| json!({"data":[]}))
}

enum Request {
    Initialize(Value),
    New(Value, String),
    Resume(Value, String),
    Configure(Value, String, Value),
    Prompt(String),
}

struct LiveTurn {
    id: String,
    prompt: Vec<Value>,
    response: String,
    changes: std::collections::BTreeMap<String, (String, String)>,
}

struct Adapter {
    path: PathBuf,
    sessions: serde_json::Map<String, Value>,
    loaded: std::collections::HashSet<String>,
    active: HashMap<String, LiveTurn>,
    pending: HashMap<u64, Request>,
    next_id: u64,
    load_session: bool,
    resume_session: bool,
    prompt_images: bool,
    to_agent: Vec<Value>,
    to_client: Vec<Value>,
}

fn read_sessions(path: &Path) -> io::Result<serde_json::Map<String, Value>> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::other),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Default::default()),
        Err(error) => Err(error),
    }
}

fn option_values(option: &Value) -> impl Iterator<Item = &Value> {
    entries(&option["options"]).flat_map(|entry| {
        entries(&entry["options"]).chain(entry["value"].is_string().then_some(entry))
    })
}

fn prompt_content(blocks: &[Value], allow_images: bool) -> io::Result<Vec<Value>> {
    let mut remaining_bytes = 24 * 1024 * 1024;
    blocks
        .iter()
        .map(|block| match strv(block, "type") {
            "text" => Ok(json!({"type":"text","text":strv(block,"text")})),
            "localImage" | "local_image" if allow_images => {
                let path = Path::new(strv(block, "path"));
                if !path.is_absolute() || !fs::metadata(path)?.is_file() {
                    return Err(io::Error::other("Choose a local image file."));
                }
                let mut bytes = Vec::new();
                fs::File::open(path)?
                    .take(remaining_bytes as u64 + 1)
                    .read_to_end(&mut bytes)?;
                if bytes.len() > remaining_bytes {
                    return Err(io::Error::other(
                        "Antigravity image attachments exceed 24 MiB.",
                    ));
                }
                let mime = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
                    "image/png"
                } else if bytes.starts_with(b"\xff\xd8\xff") {
                    "image/jpeg"
                } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
                    "image/gif"
                } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
                    "image/webp"
                } else {
                    return Err(io::Error::other(
                        "Antigravity supports PNG, JPEG, GIF and WebP attachments.",
                    ));
                };
                remaining_bytes -= bytes.len();
                Ok(json!({"type":"image","data":STANDARD.encode(bytes),"mimeType":mime}))
            }
            _ => Err(io::Error::other(
                "This attachment type is unavailable in Antigravity.",
            )),
        })
        .collect()
}

fn search_messages(turns: &Value, query: &str, limit: usize) -> Vec<Value> {
    let mut hits = Vec::new();
    if query.is_empty() {
        return hits;
    }
    for item in entries(turns).flat_map(|turn| entries(&turn["items"])) {
        let body = match strv(item, "type") {
            "agentMessage" => strv(item, "text").to_owned(),
            "userMessage" => entries(&item["content"])
                .filter(|part| part["type"] == "text")
                .map(|part| strv(part, "text"))
                .collect::<Vec<_>>()
                .join("\n"),
            _ => continue,
        };
        for (at, _) in body.to_lowercase().match_indices(query) {
            let start = body.floor_char_boundary(at.saturating_sub(55).min(body.len()));
            let end = body.ceil_char_boundary((at + query.len() + 75).min(body.len()));
            let snippet = format!(
                "{}{}{}",
                if start == 0 { "" } else { "…" },
                &body[start..end],
                if end == body.len() { "" } else { "…" }
            );
            hits.push(json!({"itemId":item["id"],"snippet":snippet}));
            if hits.len() == limit {
                return hits;
            }
        }
    }
    hits
}

impl Adapter {
    fn new(path: PathBuf) -> Self {
        Self {
            sessions: read_sessions(&path).unwrap_or_default(),
            path,
            loaded: Default::default(),
            active: Default::default(),
            pending: Default::default(),
            next_id: 0,
            load_session: false,
            resume_session: false,
            prompt_images: false,
            to_agent: Vec::new(),
            to_client: Vec::new(),
        }
    }

    fn save_session(&self, session: &str) -> io::Result<()> {
        self.write_sessions(|disk| {
            let mut record = self.sessions[session].clone();
            if let Some(current) = disk.get(session) {
                for field in ["archived", "customTitle"] {
                    if let Some(value) = current.get(field) {
                        record[field] = value.clone();
                    }
                }
            }
            disk.insert(session.into(), record);
            Ok(())
        })
    }

    fn write_sessions(
        &self,
        edit: impl FnOnce(&mut serde_json::Map<String, Value>) -> io::Result<()>,
    ) -> io::Result<()> {
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.path.with_extension("lock"))?;
        lock.lock()?;
        let mut disk = read_sessions(&self.path)?;
        edit(&mut disk)?;
        let temp = self
            .path
            .with_extension(format!("{}.tmp", std::process::id()));
        fs::write(&temp, serde_json::to_vec(&disk).map_err(io::Error::other)?)?;
        fs::rename(temp, &self.path)
    }

    fn set_chat_field(&mut self, id: Value, session: &str, field: &str, value: Value) {
        match self.write_sessions(|disk| {
            let record = disk
                .get_mut(session)
                .ok_or_else(|| io::Error::other("Antigravity chat is missing."))?;
            record[field] = value.clone();
            Ok(())
        }) {
            Ok(()) => {
                self.sessions.get_mut(session).unwrap()[field] = value;
                self.reply(id, json!({}));
            }
            Err(error) => self.error(id, -32603, &error.to_string()),
        }
    }

    fn send_request(&mut self, method: &str, params: Value, purpose: Request) {
        self.next_id += 1;
        self.pending.insert(self.next_id, purpose);
        self.to_agent
            .push(json!({"jsonrpc":"2.0","id":self.next_id,"method":method,"params":params}));
    }

    fn reply(&mut self, id: Value, result: Value) {
        self.to_client.push(json!({"id":id,"result":result}));
    }

    fn error(&mut self, id: Value, code: i32, message: &str) {
        self.to_client
            .push(json!({"id":id,"error":{"code":code,"message":message}}));
    }

    fn event(&mut self, method: &str, params: Value) {
        self.to_client
            .push(json!({"method":method,"params":params}));
    }

    fn thread(&self, session: &str, include_turns: bool) -> Value {
        let stored = &self.sessions[session];
        let title = stored["customTitle"]
            .as_str()
            .unwrap_or_else(|| strv(stored, "title"));
        json!({
            "id":format!("agy-{session}"),
            "cwd":stored["cwd"],
            "name":title,
            "preview":title,
            "model":self.option(session, "model").map(|option| &option["currentValue"]),
            "reasoningEffort":self.option(session, "thought_level").map(|option| &option["currentValue"]),
            "status":{"type":if self.active.contains_key(session) {"active"} else {"idle"}},
            "turns":if include_turns { stored["turns"].clone() } else { json!([]) }
        })
    }

    fn option(&self, session: &str, category: &str) -> Option<&Value> {
        self.sessions.get(session).and_then(|record| {
            entries(&record["configOptions"])
                .find(|option| option["type"] == "select" && option["category"] == category)
        })
    }

    fn config(&mut self, session: &str, result: &Value) {
        if result["configOptions"].is_array() {
            if let Some(record) = self.sessions.get_mut(session) {
                record["configOptions"] = result["configOptions"].clone();
            }
        }
    }

    fn catalog(&self, session: &str) -> Value {
        let Some(model) = self.option(session, "model") else {
            return json!({"data":[{"model":"antigravity","displayName":"Antigravity CLI default","isDefault":true}]});
        };
        let effort = self
            .option(session, "thought_level")
            .unwrap_or(&Value::Null);
        let efforts: Vec<_> = option_values(effort)
            .map(|value| json!({"reasoningEffort":value["value"]}))
            .collect();
        let data: Vec<_> = option_values(model)
            .map(|value| json!({
                "model":value["value"],"displayName":value["name"],
                "isDefault":value["value"]==model["currentValue"],
                "defaultReasoningEffort":effort["currentValue"],"supportedReasoningEfforts":efforts
            })).collect();
        json!({"data":data})
    }

    fn client(&mut self, value: Value) {
        let id = value["id"].clone();
        let p = &value["params"];
        let session = strv(p, "threadId").strip_prefix("agy-").unwrap_or("");
        match strv(&value, "method") {
            "" if !id.is_null() => {
                let mut response = value;
                response["jsonrpc"] = json!("2.0");
                self.to_agent.push(response);
            }
            "initialize" => self.send_request("initialize",
                json!({"protocolVersion":1,"clientInfo":{"name":"codex-lite","version":env!("CARGO_PKG_VERSION")},"clientCapabilities":{}}),
                Request::Initialize(id)),
            "initialized" | "thread/unsubscribe" if id.is_null() => {}
            "account/read" => self.reply(id, json!({"account":{"type":"antigravity"}})),
            "thread/unsubscribe" => self.reply(id, json!({})),
            "config/read" => self.reply(id, json!({"config":{}})),
            "model/list" => self.reply(id, self.catalog(session)),
            "thread/list" => {
                if let Ok(disk) = read_sessions(&self.path) {
                    for (session, record) in disk {
                        if !self.loaded.contains(&session) {
                            self.sessions.insert(session, record);
                        } else if let Some(current) = self.sessions.get_mut(&session) {
                            for field in ["archived", "customTitle"] {
                                if let Some(value) = record.get(field) { current[field] = value.clone(); }
                            }
                        }
                    }
                }
                let archived = p["archived"] == true;
                let mut rows: Vec<_> = self.sessions.iter().filter(|(_, record)| (record["archived"] == true) == archived)
                    .map(|(session, _)| self.thread(session, false)).collect();
                rows.sort_by_key(|row| strv(row, "name").to_ascii_lowercase());
                let skip = p["cursor"].as_str().and_then(|value| value.parse::<usize>().ok()).unwrap_or(0).min(rows.len());
                let limit = p["limit"].as_u64().unwrap_or(60).clamp(1, 100) as usize;
                let end = rows.len().min(skip + limit);
                self.reply(id, json!({"data":rows[skip..end],"nextCursor":(end < rows.len()).then(|| end.to_string())}));
            }
            "thread/name/set" if self.sessions.contains_key(session) => {
                let name = strv(p, "name").trim();
                if name.is_empty() || name.chars().count() > 200 {
                    self.error(id, -32602, "Enter a chat name up to 200 characters.");
                } else {
                    self.set_chat_field(id, session, "customTitle", json!(name));
                }
            }
            "thread/archive" | "thread/unarchive" if self.sessions.contains_key(session) => {
                if self.active.contains_key(session) {
                    self.error(id, -32000, "Stop the active Antigravity turn first.");
                } else {
                    self.set_chat_field(id, session, "archived", json!(value["method"] == "thread/archive"));
                }
            }
            "thread/search" => {
                let query = strv(p, "searchTerm").trim().to_lowercase();
                let limit = p["limit"].as_u64().unwrap_or(60).clamp(1, 100) as usize;
                let mut rows: Vec<_> = self.sessions.iter().filter(|(_, record)| record["archived"] != true).filter_map(|(session, record)| {
                    let matches = search_messages(&record["turns"], &query, 1);
                    let snippet = matches.first().map(|value| strv(value, "snippet"));
                    let thread = self.thread(session, false);
                    (snippet.is_some() || strv(&thread, "name").to_lowercase().contains(&query))
                        .then(|| json!({"thread":thread,"snippet":snippet.unwrap_or("")}))
                }).collect();
                rows.sort_by_key(|row| strv(&row["thread"], "name").to_lowercase());
                rows.truncate(limit);
                self.reply(id, json!({"data":rows}));
            }
            "thread/searchOccurrences" if self.sessions.contains_key(session) => {
                let query = strv(p, "searchTerm").trim().to_lowercase();
                let limit = p["limit"].as_u64().unwrap_or(50).clamp(1, 100) as usize;
                let hits = search_messages(&self.sessions[session]["turns"], &query, limit);
                self.reply(id, json!({"data":hits}));
            }
            "thread/start" => {
                let cwd = strv(p, "cwd").to_owned();
                if !Path::new(&cwd).is_absolute() || !Path::new(&cwd).is_dir() {
                    self.error(id, -32602, "Choose an existing workspace folder.");
                    return;
                }
                self.send_request("session/new",json!({"cwd":cwd,"mcpServers":[]}), Request::New(id,cwd.clone()));
            }
            "thread/read" if self.sessions.contains_key(session) => self.reply(id, json!({"thread":self.thread(session, p["includeTurns"] == true)})),
            "thread/turns/list" if self.sessions.contains_key(session) => {
                let skip = p["cursor"].as_str().and_then(|value| value.parse::<usize>().ok()).unwrap_or(0);
                let limit = p["limit"].as_u64().unwrap_or(12).clamp(1,100) as usize;
                let turns = &self.sessions[session]["turns"];
                let total = turns.as_array().map_or(0,Vec::len);
                let data: Vec<_> = turns.as_array().into_iter().flatten()
                    .rev().skip(skip).take(limit).cloned().collect();
                let next = skip.saturating_add(data.len());
                self.reply(id,json!({"data":data,"nextCursor":(next<total).then(||next.to_string())}));
            }
            "thread/resume" if self.sessions.contains_key(session) => {
                if self.loaded.contains(session) {
                    self.reply(id,json!({"thread":self.thread(session,true)}));
                } else {
                    let method = if self.resume_session { "session/resume" } else if self.load_session {
                        "session/load"
                    } else {
                        self.error(id,-32601,"This Antigravity CLI cannot resume saved sessions.");
                        return;
                    };
                    self.send_request(method,json!({"sessionId":session,"cwd":self.sessions[session]["cwd"],"mcpServers":[]}),
                        Request::Resume(id,session.into()));
                }
            }
            "turn/start" if self.loaded.contains(session) => self.prompt(id, session, p),
            "turn/interrupt" if self.active.contains_key(session) => {
                self.to_agent.push(json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":session}}));
                self.reply(id,json!({}));
            }
            _ if !id.is_null() => self.error(id,-32601,"This action is unavailable in Antigravity mode."),
            _ => {}
        }
    }

    fn prompt(&mut self, id: Value, session: &str, params: &Value) {
        if self.active.contains_key(session) {
            self.error(id, -32000, "Antigravity chat is already working.");
            return;
        }
        let blocks: Vec<_> = entries(&params["input"]).cloned().collect();
        if blocks.is_empty() {
            self.error(id, -32602, "Enter a message or attach an image.");
            return;
        }
        for (field, category) in [
            ("model", "model"),
            ("effort", "thought_level"),
            ("collaborationMode", "mode"),
        ] {
            let requested = if category == "mode" {
                strv(&params[field], "mode")
            } else {
                strv(params, field)
            };
            if let Some(option) = self.option(session, category).filter(|option| {
                !requested.is_empty()
                    && option["currentValue"] != requested
                    && option_values(option).any(|choice| choice["value"] == requested)
            }) {
                let command =
                    json!({"sessionId":session,"configId":option["id"],"value":requested});
                let mut remaining = params.clone();
                remaining[field] = Value::Null;
                self.send_request(
                    "session/set_config_option",
                    command,
                    Request::Configure(id, session.into(), remaining),
                );
                return;
            }
        }
        let content = match prompt_content(&blocks, self.prompt_images) {
            Ok(content) => content,
            Err(error) => {
                self.error(id, -32602, &error.to_string());
                return;
            }
        };
        let turn_id = format!("agy-{}-{}", std::process::id(), self.next_id + 1);
        self.active.insert(
            session.into(),
            LiveTurn {
                id: turn_id.clone(),
                prompt: blocks.clone(),
                response: String::new(),
                changes: Default::default(),
            },
        );
        self.send_request(
            "session/prompt",
            json!({"sessionId":session,"prompt":content}),
            Request::Prompt(session.into()),
        );
        self.reply(id, json!({"turn":{"id":turn_id,"status":"inProgress"}}));
        let thread = format!("agy-{session}");
        self.event(
            "turn/started",
            json!({"threadId":thread,"turn":{"id":turn_id,"status":"inProgress"}}),
        );
        self.event(
            "item/completed",
            json!({"threadId":thread,"turnId":turn_id,
            "item":{"id":format!("{turn_id}-user"),"type":"userMessage","content":blocks}}),
        );
    }

    fn agent(&mut self, value: Value) {
        if value["method"] == "session/update" {
            self.update(&value["params"]);
            return;
        }
        if value["method"] == "session/request_permission" && !value["id"].is_null() {
            let mut request = value;
            request["method"] = json!("antigravity/permission");
            self.to_client.push(request);
            return;
        }
        if !value["method"].is_null() {
            if !value["id"].is_null() {
                self.to_agent.push(json!({"jsonrpc":"2.0","id":value["id"],"error":{"code":-32601,"message":"Unsupported client method"}}));
            }
            return;
        }
        let Some(request) = value["id"].as_u64().and_then(|id| self.pending.remove(&id)) else {
            return;
        };
        let error = value["error"]["message"].as_str();
        let result = &value["result"];
        match request {
            Request::Initialize(id) => {
                if error.is_none() && result["protocolVersion"] == 1 {
                    let caps = &result["agentCapabilities"];
                    self.load_session = caps["loadSession"] == true;
                    self.resume_session = caps["sessionCapabilities"]["resume"].is_object();
                    self.prompt_images = caps["promptCapabilities"]["image"] == true;
                    self.reply(id, json!({}));
                } else {
                    self.error(
                        id,
                        -32603,
                        error.unwrap_or("Antigravity must support ACP version 1."),
                    );
                }
            }
            Request::New(id, cwd) => {
                let session = strv(result, "sessionId");
                if !session.is_empty()
                    && session.len() <= 90
                    && session
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
                    && error.is_none()
                {
                    self.sessions.insert(
                        session.into(),
                        json!({"cwd":cwd,"title":"Antigravity chat","turns":[]}),
                    );
                    self.config(session, result);
                    if let Err(error) = self.save_session(session) {
                        self.sessions.remove(session);
                        self.error(
                            id,
                            -32603,
                            &format!("Could not save Antigravity chat. {error}"),
                        );
                        return;
                    }
                    self.loaded.insert(session.into());
                    let model = self
                        .option(session, "model")
                        .map_or("antigravity", |option| strv(option, "currentValue"));
                    self.reply(
                        id,
                        json!({"thread":self.thread(session,true),"model":model}),
                    );
                } else {
                    self.error(
                        id,
                        -32603,
                        error.unwrap_or("Antigravity did not return a usable session ID."),
                    );
                }
            }
            Request::Resume(id, session) => {
                if let Some(error) = error {
                    self.error(id, -32603, error);
                } else {
                    self.config(&session, result);
                    self.loaded.insert(session.clone());
                    let model = self
                        .option(&session, "model")
                        .map_or("antigravity", |option| strv(option, "currentValue"));
                    self.reply(
                        id,
                        json!({"thread":self.thread(&session,true),"model":model}),
                    );
                }
            }
            Request::Configure(id, session, remaining) => {
                if let Some(error) = error {
                    self.error(id, -32603, error);
                } else {
                    self.config(&session, result);
                    self.prompt(id, &session, &remaining);
                }
            }
            Request::Prompt(session) => self.finish_prompt(&session, result, error),
        }
    }

    fn update(&mut self, params: &Value) {
        let session = strv(params, "sessionId");
        let update = &params["update"];
        if update["sessionUpdate"] == "usage_update" && self.sessions.contains_key(session) {
            if let (Some(used), Some(size)) = (update["used"].as_u64(), update["size"].as_u64()) {
                if size > 0 {
                    self.event(
                        "thread/tokenUsage/updated",
                        json!({"threadId":format!("agy-{session}"),
                        "tokenUsage":{"last":{"totalTokens":used},"modelContextWindow":size}}),
                    );
                }
            }
            return;
        }
        if update["sessionUpdate"] == "config_option_update" {
            self.config(session, update);
            let catalog = self.catalog(session);
            self.event(
                "antigravity/models",
                json!({"threadId":format!("agy-{session}"),"data":catalog["data"]}),
            );
            return;
        }
        let Some(turn) = self.active.get_mut(session) else {
            return;
        }; // Stored transcript supplies replay.
        let thread = format!("agy-{session}");
        let turn_id = turn.id.clone();
        let chunk = strv(&update["content"], "text");
        match strv(update, "sessionUpdate") {
            "agent_message_chunk" if !chunk.is_empty() => {
                turn.response.push_str(chunk);
                self.event(
                    "item/agentMessage/delta",
                    json!({"threadId":thread,"turnId":turn_id,
                    "itemId":format!("{turn_id}-agent"),"delta":chunk}),
                );
            }
            "agent_thought_chunk" => self.event(
                "item/reasoning/textDelta",
                json!({"threadId":thread,"turnId":turn_id,"itemId":format!("{turn_id}-thought")}),
            ),
            "tool_call" | "tool_call_update" => {
                let id = strv(update, "toolCallId");
                if id.is_empty() {
                    return;
                }
                let done = matches!(strv(update, "status"), "completed" | "failed");
                let mut changed = false;
                if update["status"] == "completed" {
                    for item in entries(&update["content"]).filter(|item| item["type"] == "diff") {
                        let path = strv(item, "path");
                        if path.is_empty() || path.len() > 1024 || path.contains(['\r', '\n']) {
                            continue;
                        }
                        if !turn.changes.contains_key(path) && turn.changes.len() >= 20 {
                            continue;
                        }
                        let excerpt = |key| strv(item, key).chars().take(2048).collect::<String>();
                        turn.changes
                            .entry(path.into())
                            .and_modify(|(_, after)| *after = excerpt("newText"))
                            .or_insert_with(|| (excerpt("oldText"), excerpt("newText")));
                        changed = true;
                    }
                }
                let diff = changed.then(|| {
                    turn.changes
                        .iter()
                        .map(|(path, (before, after))| {
                            let mut text = format!("--- {path}\n+++ {path}\n");
                            for line in before.lines() {
                                text.push_str(&format!("-{line}\n"));
                            }
                            for line in after.lines() {
                                text.push_str(&format!("+{line}\n"));
                            }
                            text
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                });
                if let Some(diff) = diff {
                    self.event(
                        "turn/diff/updated",
                        json!({"threadId":thread,"turnId":turn_id,"diff":diff}),
                    );
                }
                self.event(if done {"item/completed"} else {"item/started"},
                    json!({"threadId":thread,"turnId":turn_id,
                        "item":{"id":id,"type":"mcpToolCall","tool":strv(update,"title"),"status":strv(update,"status")}}));
            }
            _ => {}
        }
    }

    fn finish_prompt(&mut self, session: &str, result: &Value, error: Option<&str>) {
        let Some(turn) = self.active.remove(session) else {
            return;
        };
        let mut status = if error.is_some() {
            "failed"
        } else if result["stopReason"] == "cancelled" {
            "interrupted"
        } else {
            "completed"
        };
        let mut failure = error.map(str::to_owned);
        let thread = format!("agy-{session}");
        let mut stored = json!({"id":turn.id,"status":status,"items":[
            {"id":format!("{}-user",turn.id),"type":"userMessage","content":turn.prompt},
            {"id":format!("{}-agent",turn.id),"type":"agentMessage","text":turn.response}
        ]});
        let record = self
            .sessions
            .get_mut(session)
            .expect("active session is registered");
        if record["title"] == "Antigravity chat" {
            let title: String = entries(&stored["items"][0]["content"])
                .flat_map(|content| strv(content, "text").split_whitespace())
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(75)
                .collect();
            if !title.is_empty() {
                record["title"] = json!(title);
            }
        }
        record["turns"]
            .as_array_mut()
            .expect("stored turns are an array")
            .push(stored.clone());
        if let Err(error) = self.save_session(session) {
            status = "failed";
            failure = Some(format!("Could not save Antigravity history. {error}"));
        }
        stored["status"] = json!(status);
        if let Some(failure) = failure {
            stored["error"] = json!({"message":failure});
        }
        self.event("turn/completed", json!({"threadId":thread,"turn":stored}));
    }
}

#[cfg(test)]
#[test]
fn prototype_streams_changes_model_cancels_and_reopens_a_chat() {
    let folder = std::env::temp_dir().join(format!("codex-lite-acp-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    let path = folder.join("sessions.json");
    let mut adapter = Adapter::new(path.clone());
    adapter.client(json!({"id":1,"method":"initialize"}));
    assert_eq!(
        adapter.to_agent.last().unwrap()["params"]["protocolVersion"],
        1
    );
    adapter.agent(json!({"id":1,"result":{"protocolVersion":1,"agentCapabilities":{"sessionCapabilities":{"resume":{}}}}}));
    adapter.client(json!({"id":2,"method":"thread/start","params":{"cwd":folder}}));
    assert_eq!(adapter.to_agent.last().unwrap()["method"], "session/new");
    let mut options = json!([{
        "id":"model","category":"model","type":"select","currentValue":"first",
        "options":[{"value":"first","name":"First"},{"value":"second","name":"Second"}]
    }]);
    adapter.agent(json!({"id":2,"result":{"sessionId":"demo","configOptions":options}}));
    assert_eq!(adapter.catalog("demo")["data"][1]["displayName"], "Second");
    adapter.client(json!({"id":3,"method":"turn/start","params":{
        "threadId":"agy-demo","model":"second","input":[{"type":"text","text":"Prompt"}]
    }}));
    assert_eq!(
        adapter.to_agent.last().unwrap()["params"]["value"],
        "second"
    );
    options[0]["currentValue"] = json!("second");
    adapter.agent(json!({"id":3,"result":{"configOptions":options}}));
    assert_eq!(adapter.to_agent.last().unwrap()["method"], "session/prompt");
    for text in ["First", " chunk"] {
        adapter.agent(json!({"method":"session/update","params":{"sessionId":"demo",
            "update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":text}}
        }}));
    }
    assert!(adapter
        .to_client
        .iter()
        .any(|event| event["method"] == "item/agentMessage/delta"));
    adapter.agent(
        json!({"method":"session/update","params":{"sessionId":"demo",
            "update":{"sessionUpdate":"usage_update","used":500,"size":2000}
        }}),
    );
    assert_eq!(
        adapter.to_client.last().unwrap()["params"]["tokenUsage"]["last"]["totalTokens"],
        500
    );
    adapter.agent(
        json!({"method":"session/update","params":{"sessionId":"demo",
            "update":{"sessionUpdate":"tool_call_update","toolCallId":"change","status":"completed",
                "content":[{"type":"diff","path":"notes.txt","oldText":"before","newText":"after"}]}
        }}),
    );
    assert!(adapter
        .to_client
        .iter()
        .any(|event| event["method"] == "turn/diff/updated"
            && strv(&event["params"], "diff").contains("-before\n+after")));
    adapter.client(json!({"id":4,"method":"turn/interrupt","params":{"threadId":"agy-demo"}}));
    assert_eq!(adapter.to_agent.last().unwrap()["method"], "session/cancel");
    adapter.agent(json!({"id":4,"result":{"stopReason":"cancelled"}}));
    let restored = read_sessions(&path).unwrap();
    assert_eq!(restored["demo"]["turns"][0]["status"], "interrupted");
    assert_eq!(
        restored["demo"]["turns"][0]["items"][1]["text"],
        "First chunk"
    );
    let mut reopen = Adapter::new(path);
    reopen.resume_session = true;
    reopen.client(json!({"id":5,"method":"thread/resume","params":{"threadId":"agy-demo"}}));
    assert_eq!(reopen.to_agent.last().unwrap()["method"], "session/resume");
    reopen.agent(json!({"id":1,"result":{}}));
    assert_eq!(
        reopen.to_client.last().unwrap()["result"]["thread"]["id"],
        "agy-demo"
    );
    reopen.client(json!({"id":6,"method":"thread/name/set","params":{"threadId":"agy-demo","name":"Renamed"}}));
    reopen.client(json!({"id":7,"method":"thread/archive","params":{"threadId":"agy-demo"}}));
    reopen.client(json!({"id":8,"method":"thread/list"}));
    assert_eq!(
        reopen.to_client.last().unwrap()["result"]["data"],
        json!([])
    );
    reopen.client(json!({"id":9,"method":"thread/list","params":{"archived":true}}));
    assert_eq!(
        reopen.to_client.last().unwrap()["result"]["data"][0]["name"],
        "Renamed"
    );
    reopen.client(json!({"id":10,"method":"thread/unarchive","params":{"threadId":"agy-demo"}}));
    reopen.client(json!({"id":11,"method":"thread/list"}));
    assert_eq!(
        reopen.to_client.last().unwrap()["result"]["data"][0]["name"],
        "Renamed"
    );
}

#[test]
#[cfg(test)]
fn cli_catalog_groups_efforts_and_images_use_acp_content() {
    let catalog = cli_models(
        "gemini-4-hydrogen-high\tGemini 4 Hydrogen (High)\n\
        gemini-4-hydrogen-xhigh\tGemini 4 Hydrogen (XHigh)\n\
        gpt-oss-120b-medium\tGPT-OSS 120B (Medium)\n",
    );
    assert_eq!(catalog["data"][0]["model"], "gemini-4-hydrogen");
    assert_eq!(
        catalog["data"][0]["supportedReasoningEfforts"][1]["reasoningEffort"],
        "xhigh"
    );
    assert_eq!(catalog["data"][1]["model"], "gpt-oss-120b-medium");

    let path =
        std::env::temp_dir().join(format!("codex-lite-acp-image-{}.png", std::process::id()));
    let bytes = b"\x89PNG\r\n\x1a\n";
    fs::write(&path, bytes).unwrap();
    let input = [json!({"type":"localImage","path":path})];
    assert!(prompt_content(&input, false).is_err());
    let result = prompt_content(&input, true).unwrap();
    assert_eq!(result[0]["type"], "image");
    assert_eq!(result[0]["mimeType"], "image/png");
    assert_eq!(result[0]["data"], STANDARD.encode(bytes));
    fs::remove_file(path).unwrap();
}
