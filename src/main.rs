#![windows_subsystem = "windows"]
mod account_setup;
mod appearance;
mod antigravity;
mod antigravity_account;
mod archive;
mod browser;
mod chatmenu;
mod chat_search;
mod document;
mod completion;
mod editor;
mod extras;
mod file_links;
mod followup;
mod footer;
mod form;
mod frame;
mod gallery;
mod images;
mod instance;
mod models;
mod notifications;
mod options;
mod order;
mod paths;
mod personal;
mod popup;
mod question_panel;
mod questions;
mod remote;
mod resume;
mod schedule;
mod scrollbar;
mod server;
mod shortcuts;
mod spelling;
mod surface;
mod theme;
mod transcript_menu;
mod updates;
mod usage_history;
mod usage_page;
mod usage_web;
mod vanilla_tasks;
mod window_placement;
mod workspace;
use models::{Choice, Model};
use serde_json::{json, Value};
use server::Server;
use std::{cell::RefCell, collections::HashMap, mem::zeroed, path::Path};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{
        LibraryLoader::GetModuleHandleW,
        Power::{SetThreadExecutionState, ES_CONTINUOUS, ES_SYSTEM_REQUIRED},
    },
    UI::{
        Controls::*,
        Input::KeyboardAndMouse::{
            EnableWindow, GetFocus, GetKeyState, SetFocus, VK_CONTROL, VK_ESCAPE, VK_MENU,
            VK_RETURN, VK_SHIFT,
        },
        WindowsAndMessaging::*,
    },
};

type H = HWND;
const PLUS: usize = 142;
const OPTIONS: usize = 137;
const APP_ICON: usize = 101;
const UI_FONT: &str = "Segoe UI";
const OUTPUT_ID: usize = 133;
const INPUT_ID: usize = 134;
const SERVER_READY: u32 = WM_APP + 1;
const SERVER_DRAIN_TIMER: usize = 1;
const POPUP_PALETTE_CHANGED: u32 = WM_APP + 116;
const WINDOW_REACTIVATED: u32 = WM_APP + 115;
const USAGE: usize = 135;
const CONTEXT: usize = 136;
const CONTEXT_NOTIFY: u32 = 0x0100;
const WRITER_RETRY_TIMER: usize = 83;
const IDLE_WRITER_TIMER: usize = 84;
const WRITER_RETRY_DELAY_MS: u32 = 6000;
const REFRESH_LIMITS: u32 = WM_APP + 7;
const NEW: usize = 101;
const SIDEBAR_SEARCH: usize = 145;
const SEARCH_TIMER: usize = 91;
const JUMP_LATEST: usize = 146;
const REFRESH_CHAT: usize = 147;
const SIDEBAR_TOGGLE: usize = 149;
const SIDEBAR_NEW_CHAT: usize = 150;
const SIDEBAR_MOTION_TIMER: usize = 0x5349;
const SIDEBAR_MOTION_MS: u64 = 190;
const OUTPUT_SCROLLED: u32 = WM_APP + 79;
const TRANSCRIPT_ACTION: u32 = WM_APP + 80;
const INLINE_ACTION_AT: u32 = WM_APP + 81;
const COPY_PROMPT_AT: u32 = WM_APP + 92;
const CHIP_BASE: usize = 200;
const CHIP_LIMIT: usize = 4;
const LIST: usize = 103;
const MORE: usize = 104;
const DIFF: usize = 106;
const SEND: usize = 107;
const TURN_ACTION: usize = 108;
const MODEL: usize = 110;
const NAV_TITLE: usize = 120;
const HEADING: usize = 121;
const STATUS: usize = 122;
const WORK_LABEL: usize = 123;
const OWNER_LABEL: u32 = 0x0d;
const HISTORY_UP: u32 = WM_APP + 19;
const PROGRESS_TIMER: usize = 93;
const STEER_STATUS_TIMER: usize = 94;
const FOLLOW_UP_SENT: &str = "Follow-up sent to the current turn";
const COMPLETION_WATCH_TIMER: usize = 95;
const TRANSCRIPT_TOP: i32 = 86;
const COMPOSER_BOTTOM: i32 = 83;
const COMPOSER_GAP: i32 = 18;
const COMPOSER_MAX_LINES: i32 = 13;
const TITLE_EDIT: usize = 141;
thread_local! {static APP:RefCell<Option<App>>=const{RefCell::new(None)};}
thread_local! {
    static CLICK_OWNER: std::cell::Cell<H> = const { std::cell::Cell::new(0) };
    static COMPLETION_ACKNOWLEDGED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

unsafe fn acknowledge_app_click(owner: H, message: &MSG) {
    if owner == 0
        || !matches!(message.message,
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN
            | WM_LBUTTONDBLCLK | WM_RBUTTONDBLCLK | WM_MBUTTONDBLCLK | WM_XBUTTONDBLCLK
            | WM_NCLBUTTONDOWN | WM_NCRBUTTONDOWN | WM_NCMBUTTONDOWN | WM_NCXBUTTONDOWN
            | WM_NCLBUTTONDBLCLK | WM_NCRBUTTONDBLCLK | WM_NCMBUTTONDBLCLK | WM_NCXBUTTONDBLCLK)
        || GetAncestor(message.hwnd, GA_ROOTOWNER) != owner
    {
        return;
    }
    COMPLETION_ACKNOWLEDGED.set(true);
    APP.with(|state| {
        if let Ok(mut state) = state.try_borrow_mut() {
            if let Some(app) = state.as_mut() {
                // A sidebar click that opens another chat is acknowledged by
                // select() once that chat becomes current.
                if message.hwnd == app.list
                    && matches!(message.message, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK)
                    && !app.starting_turn()
                    && !app.extra.scheduled_window
                    && !scrollbar::sidebar_scrollbar_at(app.list, message.lParam)
                    && order::row_at(app.list, message.lParam)
                        .and_then(|row| usize::try_from(order::item(app.list, row)).ok())
                        .and_then(|row| app.rows.get(row))
                        .is_some_and(|(id, _)| *id != app.selected)
                {
                    COMPLETION_ACKNOWLEDGED.set(false);
                    return;
                }
                app.acknowledge_completions();
            }
        }
    });
}

unsafe extern "system" fn observe_click(code: i32, removed: usize, message: isize) -> isize {
    if code >= 0 && removed == PM_REMOVE as usize && message != 0 {
        acknowledge_app_click(CLICK_OWNER.get(), &*(message as *const MSG));
    }
    CallNextHookEx(0, code, removed, message)
}
fn wide(s: &str) -> Vec<u16> {
    s.replace('\0', "�").encode_utf16().chain(Some(0)).collect()
}
fn text(h: H) -> String {
    unsafe {
        let mut b = vec![0; GetWindowTextLengthW(h) as usize + 1];
        let n = GetWindowTextW(h, b.as_mut_ptr(), b.len() as i32);
        String::from_utf16_lossy(&b[..n as usize])
    }
}
fn set(h: H, s: &str) {
    unsafe {
        SetWindowTextW(h, wide(s).as_ptr());
    }
}
fn strv<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}
fn server_error_label(message: &str, fallback: &'static str) -> &'static str {
    let message = message.to_ascii_lowercase();
    if message.contains("is closing") && message.contains("thread/resume") {
        "Chat closing"
    } else if message.contains("already has an active writer") {
        "Chat busy"
    } else if message.contains("rate limit") || message.contains("usage limit") {
        "Rate limited"
    } else if message.contains("context window") || message.contains("context length") {
        "Context limit"
    } else if message.contains("overloaded") || message.contains("at capacity") {
        "Service overloaded"
    } else if message.contains("unauthorized") || message.contains("not authenticated") {
        "Sign-in required"
    } else {
        fallback
    }
}
const USAGE_LIMIT_NOTICE: u32 = WM_APP + 0x173;

fn usage_limit_popup(owner: H, reset: Option<i64>, preview: bool) -> bool {
    let mut detail =
        "Open Usage to see your reset time, available resets, and credit options.".to_owned();
    if let Some(reset) = reset {
        detail = format!("{}.\r\n\r\n{detail}", footer::reset_text(Some(reset)));
    }
    if preview {
        detail = format!("Preview with a sample reset time.\r\n\r\n{detail}");
    }
    form::confirm_with_title(owner, "Usage limit reached", &detail, "View usage")
}

fn sample_usage_reset_time() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
        + 86_400
}

fn usage_limit_error(error: &Value) -> bool {
    let message = strv(error, "message").to_ascii_lowercase();
    error["codexErrorInfo"] == "usageLimitExceeded"
        || error["data"]["codexErrorInfo"] == "usageLimitExceeded"
        || message.contains("hit your usage limit")
        || message.contains("reached your usage limit")
        || message.contains("usage limit reached")
        || message.contains("usage limit exceeded")
}
fn entries(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}
fn label(v: &Value) -> String {
    let name = strv(v, "name");
    let s = if name.is_empty() {
        strv(v, "preview")
    } else {
        name
    };
    let title: String = s
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(85)
        .collect();
    if title.is_empty() {
        "Untitled chat".into()
    } else {
        title
    }
}
#[derive(Clone)]
struct WorkSummary {
    duration_ms: Option<u64>,
    lines: Vec<String>,
    expanded: bool,
}
#[derive(Clone)]
struct ActivityItem {
    id: String,
    agent: bool,
    phase: String,
    text: String,
}

impl ActivityItem {
    fn read(item: &Value) -> Option<Self> {
        let kind = strv(item, "type");
        let text = match kind {
            "agentMessage" => strv(item, "text").to_owned(),
            "commandExecution" => format!("Ran {}", strv(item, "command")),
            "fileChange" => {
                let paths = entries(&item["changes"])
                    .map(|change| strv(change, "path"))
                    .collect::<Vec<_>>();
                format!("Changed {}", paths.join(", "))
            }
            "webSearch" => format!("Searched the web for {}", strv(item, "query")),
            "plan" => strv(item, "text").to_owned(),
            "mcpToolCall" => format!("Used {}", strv(item, "tool")),
            _ => return None,
        };
        (!text.trim().is_empty() || (kind == "agentMessage" && item["questions"].is_array())).then(
            || Self {
                id: strv(item, "id").to_owned(),
                agent: kind == "agentMessage",
                phase: strv(item, "phase").to_owned(),
                text,
            },
        )
    }
}

#[derive(Default)]
struct History {
    messages: Vec<(String, String, String)>,
    reply_turns: HashMap<String, String>,
    patches: Vec<(String, String)>,
    shown: usize,
    work: HashMap<String, WorkSummary>,
    current_work: Vec<ActivityItem>,
    turn_started: Option<std::time::Instant>,
    compacting: bool,
    reasoning_items: std::collections::HashSet<String>,
    working_items: std::collections::HashSet<String>,
    async_questions: HashMap<String, Vec<questions::AsyncQuestion>>,
    question_answers: HashMap<String, String>,
    prompt_images: HashMap<String, Vec<Option<std::rc::Rc<images::Thumbnail>>>>,
    galleries: HashMap<String, images::Gallery>,
    older_cursor: Option<String>,
}
impl History {
    fn has_open_questions(&self, item: &str) -> bool {
        self.async_questions.get(item).is_some_and(|questions| {
            questions.iter().enumerate().any(|(index, question)| {
                !question.title.is_empty()
                    && !self
                        .question_answers
                        .contains_key(&questions::answer_key(item, index))
            })
        })
    }

    fn visible_span(&self) -> Option<(&str, &str)> {
        let first = self.messages.len().saturating_sub(self.shown);
        Some((&self.messages.get(first)?.0, &self.messages.last()?.0))
    }

    fn update(&mut self, id: &str, who: &str, value: &str, delta: bool) {
        if let Some(row) = self.messages.iter_mut().rev().find(|r| r.0 == id) {
            if delta {
                row.2.push_str(value)
            } else {
                row.2 = value.into()
            }
        } else {
            self.messages.push((id.into(), who.into(), value.into()))
        }
    }
    fn item(&mut self, v: &Value) {
        let id = strv(v, "id");
        match strv(v, "type") {
            "userMessage" => {
                let pictures: Vec<_> = entries(&v["content"])
                    .filter(|item| images::is_image(item))
                    .map(images::preview)
                    .collect();
                let has_images = !pictures.is_empty();
                if has_images {
                    self.prompt_images.insert(id.to_owned(), pictures);
                } else {
                    self.prompt_images.remove(id);
                }
                let s = entries(&v["content"])
                    .filter(|item| strv(item, "type") == "text")
                    .map(|item| document::clean_user_text(strv(item, "text"), has_images))
                    .filter(|part| !part.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n");
                if let Some(replies) = questions::decode_replies(&s) {
                    let caption = replies
                        .iter()
                        .map(|(_, answer)| answer.as_str())
                        .collect::<Vec<_>>()
                        .join("\n");
                    for (key, answer) in replies {
                        self.question_answers.insert(key, answer);
                    }
                    self.update(id, "You", &caption, false);
                } else {
                    self.update(id, "You", &document::normalize_prompt(&s), false);
                }
            }
            "agentMessage" => {
                let questions = questions::async_questions(v);
                if questions.iter().any(|question| !question.title.is_empty()) {
                    self.async_questions.insert(id.to_owned(), questions);
                }
                self.update(id, "Codex", strv(v, "text"), false);
            }
            "fileChange" => {
                let s = entries(&v["changes"])
                    .map(|c| {
                        format!(
                            "{}  {}\n{}",
                            strv(&c["kind"], "type"),
                            strv(c, "path"),
                            strv(c, "diff")
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n\n");
                if let Some(p) = self.patches.iter_mut().find(|p| p.0 == id) {
                    p.1 = s
                } else {
                    self.patches.push((id.into(), s))
                }
            }
            _ => {}
        }
    }
    fn begin_turn(&mut self) {
        self.current_work.clear();
        self.turn_started = Some(std::time::Instant::now());
        self.compacting = false;
        self.reasoning_items.clear();
        self.working_items.clear();
    }
    fn start_item(&mut self, item: &Value) {
        let id = strv(item, "id");
        match strv(item, "type") {
            "contextCompaction" => self.compacting = true,
            "reasoning" => Self::track_item(&mut self.reasoning_items, id),
            "userMessage" | "" => (),
            _ => Self::track_item(&mut self.working_items, id),
        }
    }
    fn track_item(items: &mut std::collections::HashSet<String>, id: &str) {
        if !id.is_empty() && !items.contains(id) {
            items.insert(id.to_owned());
        }
    }
    fn is_thinking(&self) -> bool {
        !self.reasoning_items.is_empty() && self.working_items.is_empty()
    }
    fn generated_image(&mut self, turn: &str, item: &Value) {
        if strv(item, "type") != "imageGeneration" {
            return;
        }
        let id = strv(item, "id");
        if id.is_empty() {
            return;
        }
        let key = format!("gallery:{}", if turn.is_empty() { id } else { turn });
        if self
            .galleries
            .get(&key)
            .is_some_and(|gallery| gallery.pictures.iter().any(|(existing, _)| existing == id))
        {
            return;
        }
        if let Some(image) = images::Generated::read(item) {
            let gallery = self.galleries.entry(key.clone()).or_default();
            let first = gallery.pictures.is_empty();
            gallery.pictures.push((id.to_owned(), image));
            if first {
                self.update(&key, "Codex", "", false);
            }
        }
    }

    fn live_item(&mut self, item: &Value) {
        let id = strv(item, "id");
        self.reasoning_items.remove(id);
        self.working_items.remove(id);
        if strv(item, "type") == "contextCompaction" {
            self.compacting = false;
        }
        self.item(item);
        if let Some(activity) = ActivityItem::read(item) {
            self.current_work.push(activity);
        }
    }
    fn complete_turn(&mut self, turn: &Value) {
        self.compacting = false;
        self.reasoning_items.clear();
        self.working_items.clear();
        for item in entries(&turn["items"]) {
            self.generated_image(strv(turn, "id"), item);
        }
        let mut items: Vec<_> = entries(&turn["items"])
            .filter_map(ActivityItem::read)
            .collect();
        for item in self.current_work.drain(..) {
            if !items.iter().any(|existing| existing.id == item.id) {
                items.push(item);
            }
        }
        let final_item = items
            .iter()
            .rfind(|item| {
                item.agent && matches!(item.phase.as_str(), "final_answer" | "finalAnswer")
            })
            .or_else(|| {
                items
                    .iter()
                    .rfind(|item| item.agent && item.phase.is_empty())
            });
        let duration_ms = turn["durationMs"]
            .as_u64()
            .or_else(|| {
                let start = turn["startedAt"].as_u64()?;
                turn["completedAt"]
                    .as_u64()?
                    .checked_sub(start)?
                    .checked_mul(1000)
            })
            .or_else(|| {
                self.turn_started
                    .map(|time| time.elapsed().as_millis() as u64)
            });
        self.turn_started = None;
        if let Some(answer) = final_item {
            self.update(&answer.id, "Codex", &answer.text, false);
            let id = strv(turn, "id");
            if turn["status"] == "completed" && !id.is_empty() {
                self.reply_turns.insert(answer.id.clone(), id.to_owned());
            }
        }
        let mut lines = Vec::new();
        for item in &items {
            if final_item.is_some_and(|answer| answer.id == item.id) {
                continue;
            }
            if item.agent && !self.async_questions.contains_key(&item.id) {
                self.messages.retain(|message| message.0 != item.id);
            }
            if !item.text.is_empty() {
                lines.push(item.text.clone());
            }
        }
        if duration_ms.is_some() || !lines.is_empty() {
            let key = final_item
                .map(|item| item.id.clone())
                .unwrap_or_else(|| format!("activity:{}", strv(turn, "id")));
            if final_item.is_none() {
                self.update(&key, "", "", false);
            }
            self.work.insert(
                key,
                WorkSummary {
                    duration_ms,
                    lines,
                    expanded: false,
                },
            );
        }
    }
    fn load(v: &Value) -> Self {
        Self::from_turns(entries(&v["turns"]))
    }
    fn from_turns<'a>(turns: impl IntoIterator<Item = &'a Value>) -> Self {
        let mut h = Self {
            shown: 24,
            ..Default::default()
        };
        for turn in turns {
            for item in entries(&turn["items"]) {
                h.generated_image(strv(turn, "id"), item);
                h.item(item);
            }
            if matches!(strv(turn, "status"), "completed" | "failed" | "interrupted") {
                h.complete_turn(turn);
            }
        }
        h
    }
    fn turn_page(page: &Value) -> Self {
        let turns = page["data"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let mut history = Self::from_turns(turns.iter().rev());
        history.older_cursor = page["nextCursor"].as_str().map(str::to_owned);
        history
    }
    fn prepend(&mut self, mut older: Self) {
        self.shown += older.messages.len();
        older.messages.append(&mut self.messages);
        older.patches.append(&mut self.patches);
        self.messages = older.messages;
        self.reply_turns.extend(older.reply_turns);
        self.patches = older.patches;
        self.work.extend(older.work);
        self.async_questions.extend(older.async_questions);
        self.question_answers.extend(older.question_answers);
        self.prompt_images.extend(older.prompt_images);
        self.galleries.extend(older.galleries);
        self.older_cursor = older.older_cursor;
    }
    #[cfg(test)]
    fn transcript(&self) -> String {
        self.messages
            .iter()
            .skip(self.messages.len().saturating_sub(self.shown))
            .map(|(_, who, s)| format!("{who}\n{s}"))
            .collect::<Vec<_>>()
            .join("\n\n")
    }
}
fn weekly_window(v: &Value) -> Option<&Value> {
    let fallback = &v["rateLimits"];
    let bucket = v["rateLimitsByLimitId"].get("codex").or_else(|| {
        (fallback["limitId"].as_str().unwrap_or("codex") == "codex").then_some(fallback)
    })?;
    weekly_bucket_window(bucket)
}

fn weekly_bucket_window(bucket: &Value) -> Option<&Value> {
    ["primary", "secondary"]
        .into_iter()
        .map(|k| &bucket[k])
        .find(|w| w["windowDurationMins"].as_i64() == Some(10080))
}
fn weekly_remaining(v: &Value) -> Option<i64> {
    weekly_window(v)
        .and_then(|w| w["usedPercent"].as_i64())
        .map(|used| 100 - used.clamp(0, 100))
}
enum Pending {
    Completion(String, u64, String),
    CompletionWatch(String, String),
    Init,
    Account,
    Limits,
    Models,
    Config,
    List(bool),
    SidebarProjects,
    SidebarSearch(String),
    SearchOccurrences(String, String, u64),
    SearchHistory(String, u64),
    Read(String, u64, bool),
    Turns(String, u64, bool),
    Rename(String, String),
    Remove(String),
    Fork,
    BranchPoints(String),
    AgentModels(String),
    LibraryConnect(String, usize),
    Library(String, usize),
    ConnectorList(String),
    AttachChat(String, String),
    Projects(Option<String>),
    ProjectMoved,
    Permissions,
    Plugins,
    Apps,
    Skills,
    Goal,
    Start,
    Resume,
    QuestionResume(String),
    QuestionSend(String, String),
    QuestionSteer(String, String),
    Release,
    Send,
    Stop(String),
    Steer(String, Box<followup::Message>),
    Queued(String),
    ResumeQueued(String),
    Remote(remote::Request),
    Archived(H),
    Unarchived(H),
    Usage(H, usage_page::Request),
}
struct RunningChat {
    history: History,
    turn: String,
    diff: String,
    workspace: String,
    inherited: Choice,
}
impl RunningChat {
    fn update(&mut self, method: &str, params: &Value) {
        match method {
            "turn/started" => {
                self.turn = strv(&params["turn"], "id").into();
                self.diff.clear();
                self.history.begin_turn();
            }
            "item/agentMessage/delta" => {
                History::track_item(&mut self.history.working_items, strv(params, "itemId"));
                self.history
                    .update(strv(params, "itemId"), "Codex", strv(params, "delta"), true)
            }
            "item/reasoning/summaryTextDelta" | "item/reasoning/textDelta" | "item/reasoning/summaryPartAdded" =>
                History::track_item(&mut self.history.reasoning_items, strv(params, "itemId")),
            "item/started" => self.history.start_item(&params["item"]),
            "item/completed" => {
                let turn = params["turnId"].as_str().unwrap_or(&self.turn);
                self.history.generated_image(turn, &params["item"]);
                self.history.live_item(&params["item"]);
            }
            "turn/diff/updated" => self.diff = strv(params, "diff").into(),
            _ => {}
        }
    }
}

struct WriterRetry {
    chat: String,
    prompt: Value,
    attempts: u8,
}

struct SidebarMotion {
    from: i32,
    transcript_width: i32,
    begin: std::time::Instant,
    added_buffering: bool,
}

unsafe fn sidebar_buffering(window: H, enable: bool) -> bool {
    let style = GetWindowLongPtrW(window, GWL_EXSTYLE);
    let flag = WS_EX_COMPOSITED as isize;
    let next = if enable { style | flag } else { style & !flag };
    if next == style {
        return false;
    }
    SetWindowLongPtrW(window, GWL_EXSTYLE, next);
    SetWindowPos(
        window, 0, 0, 0, 0, 0,
        SWP_NOREDRAW | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
    );
    true
}

struct App {
    w: H,
    status: H,
    status_message: RefCell<String>,
    steer_feedback: std::cell::Cell<&'static str>,
    progress: std::cell::Cell<Option<(&'static str, usize)>>,
    completed_chats: std::collections::HashSet<String>,
    finished_turns: std::collections::VecDeque<(String, String)>,
    watching_completions: bool,
    context: H,
    context_tip: footer::Tip,
    writer_retry: Option<WriterRetry>,
    followups: followup::Queues,
    context_usage: HashMap<String, (u64, u64)>,
    holding_awake: std::cell::Cell<bool>,
    settings: Option<(H, Box<theme::Settings>, Choice, String)>,
    restart_placement: Option<Value>,
    transcript_actions: Vec<document::Action>,
    question_panel: question_panel::Panel,
    sidebar_motion: Option<SidebarMotion>,
    deferred_transcript_action: Option<(document::Action, Option<POINT>)>,
    remote: remote::State,
    usage_page: Option<Box<usage_page::Page>>,
    search: H,
    project_names: HashMap<String, String>,
    chat_projects: HashMap<String, String>,
    remote_matches: HashMap<String, String>,
    search_occurrences: Vec<chat_search::Hit>,
    search_jump: Option<chat_search::Hit>,
    attachment_space: i32,
    composer_height: i32,
    usage: H,
    usage_tip: footer::Tip,
    weekly_meter: (Option<i64>, Option<i64>),
    usage_limit_notified: bool,
    groups: order::Groups,
    list: H,
    output: H,
    input: H,
    heading: H,
    title_edit: H,
    workspace: String,
    sidebar: H,
    project_label: H,
    title_font: isize,
    catalog: Vec<Model>,
    choice: Choice,
    inherited: Choice,
    defaults: Choice,
    new_choice: Choice,
    buttons: Vec<(usize, H)>,
    font: isize,
    ui_typography: (theme::FontFamily, u32),
    input_font: isize,
    server: Server,
    seq: u64,
    pending: HashMap<u64, Pending>,
    rows: Vec<(String, String)>,
    order: Vec<String>,
    drag_id: Option<String>,
    cursor: Option<String>,
    selected: String,
    open_thread: Option<String>,
    initial_list: bool,
    last_chat: Option<paths::LastChat>,
    resume_file: Option<std::path::PathBuf>,
    resume_bookmark: Option<resume::Bookmark>,
    extra: extras::Extras,
    run_schedule: Option<String>,
    schedule_id: Option<String>,
    resumed: bool,
    account: String,
    account_setup_busy: bool,
    history: History,
    history_epoch: u64,
    history_parts: u8,
    recent_chats: std::collections::VecDeque<(String, RunningChat)>,
    diff_mode: bool,
    live_diff: String,
    live_turn: String,
    busy: bool,
    background: HashMap<String, RunningChat>,
    online: bool,
    loading: bool,
    drafts: HashMap<String, String>,
    dirty: bool,
    scroll_to_end: bool,
    prepend_history: bool,
    wake_pending: bool,
    shows_wallpaper: bool,
}
unsafe fn control(w: H, class: &str, title: &str, style: u32, id: usize, font: isize) -> H {
    let h = CreateWindowExW(
        0,
        wide(class).as_ptr(),
        wide(title).as_ptr(),
        WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | style,
        0,
        0,
        1,
        1,
        w,
        id as isize,
        GetModuleHandleW(std::ptr::null()),
        std::ptr::null(),
    );
    SendMessageW(h, WM_SETFONT, font as usize, 1);
    if h != 0 && matches!(class, "EDIT" | "RICHEDIT50W") {
        shortcuts::install_select_all(h);
    }
    h
}
unsafe fn app_icon() -> HICON {
    LoadIconW(GetModuleHandleW(std::ptr::null()), APP_ICON as *const u16)
}
unsafe fn app_icon_at(size: i32) -> HICON {
    let icon = LoadImageW(
        GetModuleHandleW(std::ptr::null()),
        APP_ICON as *const u16,
        IMAGE_ICON,
        size,
        size,
        LR_SHARED,
    );
    if icon == 0 {
        app_icon()
    } else {
        icon
    }
}
unsafe fn app_font(face: &str, size: i32, weight: i32) -> HFONT {
    CreateFontW(
        -size,
        0,
        0,
        0,
        weight,
        0,
        0,
        0,
        1,
        0,
        0,
        5,
        0,
        wide(face).as_ptr(),
    )
}
impl App {
    unsafe fn new(w: H, server: Server) -> Self {
        let ui_typography = theme::client(|settings| (settings.ui_face, settings.ui_font_size));
        let font = app_font(ui_typography.0.name(), ui_typography.1 as i32, 400);
        let title_font = app_font(UI_FONT, 24, 600);
        let (face, size) =
            theme::general(|settings| (settings.content_face.name(), settings.content_font));
        let input_font = app_font(face, size as i32, 400);
        let sidebar = control(
            w,
            "STATIC",
            "Codex Lite",
            OWNER_LABEL,
            NAV_TITLE,
            title_font,
        );
        let project_label = control(
            w,
            "BUTTON",
            paths::DEFAULT_WORKSPACE,
            WS_TABSTOP | BS_OWNERDRAW as u32,
            WORK_LABEL,
            font,
        );
        appearance::install_hover(project_label);
        let usage = control(
            w,
            "STATIC",
            if server.antigravity { "Google usage links" } else { "Weekly usage unavailable" },
            OWNER_LABEL | 0x100,
            USAGE,
            font,
        );
        let mut usage_tip = footer::Tip::new(w, usage);
        usage_tip.set_font(input_font);
        if server.antigravity {
            usage_tip.update("Open Google's usage links");
        }
        let status = control(w, "STATIC", "Connecting…", OWNER_LABEL, STATUS, font);
        let search = control(
            w,
            "EDIT",
            "",
            WS_TABSTOP | (ES_MULTILINE | ES_CENTER | ES_AUTOHSCROLL) as u32,
            SIDEBAR_SEARCH,
            font,
        );
        appearance::install_search_style(search);
        SendMessageW(search, EM_SETLIMITTEXT, 160, 0);
        let context = control(w, "STATIC", "", OWNER_LABEL | CONTEXT_NOTIFY, CONTEXT, font);
        appearance::install_hover(context);
        let mut context_tip = footer::Tip::new(w, context);
        context_tip.set_font(input_font);
        context_tip.update("The model reports context usage after it starts responding.");
        let default_workspace = theme::workflow(|settings| settings.workspace.clone());
        set(project_label, &footer::compact(&default_workspace));
        let heading = control(
            w,
            "BUTTON",
            "New chat",
            WS_TABSTOP | BS_OWNERDRAW as u32,
            HEADING,
            title_font,
        );
        appearance::install_hover(heading);
        let title_edit = control(
            w,
            "EDIT",
            "",
            WS_TABSTOP | ES_AUTOHSCROLL as u32,
            TITLE_EDIT,
            title_font,
        );
        SendMessageW(
            title_edit,
            EM_SETMARGINS,
            (EC_LEFTMARGIN | EC_RIGHTMARGIN) as usize,
            0,
        );
        ShowWindow(title_edit, SW_HIDE);
        let list = control(
            w,
            "LISTBOX",
            "",
            WS_TABSTOP
                | WS_VSCROLL
                | (LBS_NOTIFY | LBS_NOINTEGRALHEIGHT | LBS_OWNERDRAWFIXED | LBS_HASSTRINGS) as u32,
            LIST,
            font,
        );
        MakeDragList(list);
        windows_sys::Win32::UI::Shell::SetWindowSubclass(list, Some(order::group_keys), 4, 0);
        // The system Rich Edit DLL is loaded once per process, including native tests.
        static RICH: std::sync::OnceLock<isize> = std::sync::OnceLock::new();
        RICH.get_or_init(|| {
            windows_sys::Win32::System::LibraryLoader::LoadLibraryExW(
                wide("msftedit.dll").as_ptr(),
                0,
                0x800,
            )
        });
        let output = control(
            w,
            "RICHEDIT50W",
            "",
            WS_TABSTOP | WS_VSCROLL | (ES_READONLY | ES_MULTILINE | ES_AUTOVSCROLL) as u32,
            OUTPUT_ID,
            font,
        );
        document::hide_table_gridlines(output);
        surface::install(output);
        SendMessageW(
            output,
            WM_USER + 67,
            0,
            theme::color(appearance::CANVAS) as isize,
        ); // EM_SETBKGNDCOLOR
        let mask = SendMessageW(output, WM_USER + 59, 0, 0); // EM_GETEVENTMASK
        SendMessageW(output, WM_USER + 69, 0, mask | 4 | document::ENM_LINK); // EM_SETEVENTMASK: include ENM_SCROLL
        SendMessageW(output, WM_USER + 82, 0, 0); // EM_SETUNDOLIMIT
        let input = control(
            w,
            "EDIT",
            "",
            WS_TABSTOP | WS_VSCROLL | (ES_MULTILINE | ES_WANTRETURN | ES_AUTOVSCROLL) as u32,
            INPUT_ID,
            input_font,
        );
        SendMessageW(input, EM_LIMITTEXT, 1048576, 0);
        editor::install(input);
        appearance::install_composer_hint(input);
        spelling::install(input);
        let scheme = wide("DarkMode_Explorer");
        for handle in [list, input, output] {
            SetWindowTheme(handle, scheme.as_ptr(), std::ptr::null());
        }
        for edit in [input, output] {
            SendMessageW(
                edit,
                EM_SETMARGINS,
                (EC_LEFTMARGIN | EC_RIGHTMARGIN) as usize,
                8 | (8 << 16),
            );
        }
        for hwnd in [output, list, input] {
            scrollbar::install(hwnd);
        }
        appearance::install_hover(list);
        let buttons = [
            (SIDEBAR_NEW_CHAT, "New chat"),
            (PLUS, "Add files and more"),
            (OPTIONS, "Options"),
            (SIDEBAR_TOGGLE, "Collapse chat list"),
            (JUMP_LATEST, "↓  Jump to latest"),
            (MODEL, "Model and strength"),
            (MORE, "More chats"),
            (TURN_ACTION, "Send"),
        ]
        .into_iter()
        .chain((0..CHIP_LIMIT).map(|i| (CHIP_BASE + i, "")))
        .map(|(id, s)| {
            let button = control(w, "BUTTON", s, WS_TABSTOP | BS_OWNERDRAW as u32, id, font);
            if matches!(
                id,
                MODEL | OPTIONS | PLUS | TURN_ACTION | SIDEBAR_TOGGLE | SIDEBAR_NEW_CHAT | JUMP_LATEST
            ) {
                appearance::install_hover(button);
            }
            (id, button)
        })
        .collect();
        let mut app = Self {
            w,
            status,
            status_message: RefCell::new("Connecting…".into()),
            steer_feedback: std::cell::Cell::new(""),
            progress: std::cell::Cell::new(None),
            completed_chats: std::collections::HashSet::new(),
            finished_turns: Default::default(),
            watching_completions: false,
            context,
            context_tip,
            writer_retry: None,
            followups: followup::Queues::new(),
            context_usage: HashMap::new(),
            holding_awake: std::cell::Cell::new(false),
            settings: None,
            restart_placement: None,
            transcript_actions: Vec::new(),
            question_panel: question_panel::Panel::new(w, input_font),
            sidebar_motion: None,
            deferred_transcript_action: None,
            remote: remote::State::default(),
            usage_page: None,
            search,
            project_names: HashMap::new(),
            chat_projects: HashMap::new(),
            remote_matches: Default::default(),
            search_occurrences: Vec::new(),
            search_jump: None,
            attachment_space: 0,
            composer_height: Self::composer_min_height(),
            usage,
            usage_tip,
            weekly_meter: (None, None),
            usage_limit_notified: false,
            groups: order::Groups::load(),
            list,
            output,
            input,
            heading,
            title_edit,
            workspace: default_workspace,
            sidebar,
            project_label,
            title_font,
            catalog: vec![],
            choice: Choice::new_chat(),
            new_choice: Choice::new_chat(),
            inherited: Choice::default(),
            defaults: Choice::default(),
            buttons,
            font,
            ui_typography,
            input_font,
            server,
            seq: 0,
            pending: HashMap::new(),
            rows: vec![],
            order: order::load(),
            drag_id: None,
            cursor: None,
            selected: String::new(),
            open_thread: None,
            initial_list: true,
            last_chat: None,
            resume_file: None,
            resume_bookmark: None,
            extra: Default::default(),
            run_schedule: None,
            schedule_id: None,
            resumed: false,
            account: String::new(),
            account_setup_busy: false,
            history: History {
                shown: 24,
                ..Default::default()
            },
            history_epoch: 0,
            history_parts: 0,
            recent_chats: std::collections::VecDeque::new(),
            diff_mode: false,
            live_diff: String::new(),
            live_turn: String::new(),
            busy: false,
            background: HashMap::new(),
            online: false,
            loading: false,
            drafts: HashMap::new(),
            dirty: true,
            scroll_to_end: true,
            prepend_history: false,
            wake_pending: false,
            shows_wallpaper: true,
        };
        let region = CreateRoundRectRgn(0, 0, 143, 31, 16, 16);
        if region != 0 && SetWindowRgn(app.btn(JUMP_LATEST), region, 0) == 0 {
            DeleteObject(region);
        }
        app.rebuild_list();
        app.sync_pickers();
        if app.server.responder().is_some() {
            app.initialize_server();
        } else {
            app.info("Set up your account in Settings → Account.");
        }
        app
    }
    fn initialize_server(&mut self) {
        self.req(
            Pending::Init,
            "initialize",
            json!({"clientInfo":{"name":remote::client_name(),"title":"Codex Lite","version":env!("CARGO_PKG_VERSION")},"capabilities":{"experimentalApi":true}}),
        );
    }
    fn start_account_setup(&mut self) {
        if self.account_setup_busy || self.online || self.server.antigravity {
            return;
        }
        self.account_setup_busy = true;
        let install = Server::codex_executable().is_err();
        if let Some((pane, ..)) = self.settings {
            unsafe { options::setup_status(pane, true, if install {
                "Installing Codex CLI. Your browser will open for sign-in."
            } else {
                "Finish signing in with ChatGPT in your browser."
            }); }
        }
        let window = self.w;
        std::thread::spawn(move || {
            let result = if install && account_setup::install(false).is_err() {
                1
            } else if account_setup::codex_sign_in().is_err() {
                2
            } else {
                0
            };
            unsafe { PostMessageW(window, account_setup::FINISHED, result, 0); }
        });
    }
    fn finish_account_setup(&mut self, result: usize) {
        self.account_setup_busy = false;
        let status = match result {
            1 => "Codex CLI installation failed. Check your connection and try again.",
            2 => "ChatGPT sign-in failed or expired. Try again.",
            _ => "Connecting your account…",
        };
        if let Some((pane, ..)) = self.settings {
            unsafe { options::setup_status(pane, result == 0, status); }
        }
        self.info(status);
        if result == 0 {
            self.reconnect_account();
        }
    }
    fn reconnect_account(&mut self) {
        if self.busy || !self.background.is_empty() {
            return;
        }
        match Server::launch(self.w) {
            Ok(server) => {
                let old = std::mem::replace(&mut self.server, server);
                std::thread::spawn(move || drop(old));
                self.pending.clear();
                self.online = false;
                self.resumed = false;
                self.initialize_server();
            }
            Err(_) => {
                let status = "Could not connect to the CLI. Try signing in again.";
                self.info(status);
                if let Some((pane, ..)) = self.settings {
                    unsafe { options::setup_status(pane, false, status); }
                }
            }
        }
    }
    fn release_writers_when_idle(&mut self) {
        if self.server.antigravity || !self.online || self.remote.holds_connection() {
            unsafe {
                KillTimer(self.w, IDLE_WRITER_TIMER);
            }
            return;
        }
        if self.busy
            || !self.background.is_empty()
            || !self.pending.is_empty()
            || self.writer_retry.is_some()
        {
            return;
        }
        unsafe {
            KillTimer(self.w, IDLE_WRITER_TIMER);
        }
        let replacement = match Server::launch(self.w) {
            Ok(server) => server,
            Err(_) => return,
        };
        let old = std::mem::replace(&mut self.server, replacement);
        // The app server keeps its writer handles until the process exits.
        std::thread::spawn(move || drop(old));
        self.online = false;
        self.resumed = false;
        self.catalog.clear();
        self.info("Reconnecting…");
        self.req(
            Pending::Init,
            "initialize",
            json!({"clientInfo":{"name":remote::client_name(),"title":"Codex Lite","version":env!("CARGO_PKG_VERSION")},"capabilities":{"experimentalApi":true}}),
        );
    }

    fn schedule_idle_release(&self) {
        if !self.extra.scheduled_window && !self.server.antigravity {
            unsafe {
                SetTimer(self.w, IDLE_WRITER_TIMER, 2400, None);
            }
        }
    }

    fn req(&mut self, p: Pending, method: &str, params: Value) {
        self.seq += 1;
        self.pending.insert(self.seq, p);
        self.server
            .send(json!({"id":self.seq,"method":method,"params":params}));
    }
    fn refresh_limits(&mut self) {
        if !self.server.antigravity && self.online && !self.pending.values().any(|p| matches!(p, Pending::Limits)) {
            self.req(Pending::Limits, "account/rateLimits/read", json!({}));
        }
    }
    fn show_limits(&mut self, v: &Value) {
        if self.server.antigravity {
            return;
        }
        let remaining = weekly_remaining(v);
        let reset = weekly_window(v).and_then(|w| w["resetsAt"].as_i64());
        if remaining.is_none() && self.weekly_meter == (Some(100), None) {
            return;
        }
        self.weekly_meter = (remaining, reset);
        self.usage_tip.update(&footer::limit_reset_text(reset, "Weekly usage"));
        self.update_countdown();
    }
    fn reset_usage_meter(&mut self) {
        self.weekly_meter = (Some(100), None);
        self.usage_tip.update("Refreshing the weekly reset time");
        self.update_countdown();
        self.usage_limit_notified = false;
        self.pending.retain(|_, pending| !matches!(pending,
            Pending::Limits
                | Pending::Usage(_, usage_page::Request::Limits | usage_page::Request::History)
        ));
        self.refresh_limits();
    }
    fn usage_limit_notice(&mut self) {
        self.info("Usage limit reached");
        if self.extra.scheduled_window || self.usage_limit_notified {
            return;
        }
        self.usage_limit_notified = true;
        self.refresh_limits();
        unsafe { PostMessageW(self.w, USAGE_LIMIT_NOTICE, 0, 0); }
    }
    fn update_countdown(&self) {
        if self.server.antigravity {
            return;
        }
        let (remaining, reset) = self.weekly_meter;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        let s = remaining
            .map(|n| {
                format!(
                    "{n}% weekly remaining{}",
                    reset.map_or_else(String::new, |end| footer::days_left(end, now))
                )
            })
            .unwrap_or_else(|| "Weekly usage unavailable".into());
        if text(self.usage) == s {
            return;
        }
        set(self.usage, &s);
        unsafe {
            InvalidateRect(self.usage, std::ptr::null(), 0);
        }
    }
    fn info(&self, s: &str) {
        let progress = match s {
            "Sending…" => Some("Sending"),
            "Working…" => Some("Working"),
            "Thinking…" => Some("Thinking"),
            "Compacting…" => Some("Compacting"),
            _ => None,
        };
        if let Some(label) = progress.filter(|_| !theme::client(|settings| settings.reduce_motion))
        {
            if self.progress.get().map(|(label, _)| label) != Some(label) {
                self.progress.set(Some((label, 1)));
                self.set_status_message(&format!("{label}."));
                unsafe {
                    SetTimer(self.w, PROGRESS_TIMER, 350, None);
                }
            }
            return;
        }
        if self.progress.take().is_some() {
            unsafe {
                KillTimer(self.w, PROGRESS_TIMER);
            }
        }
        self.set_status_message(if s == "Ready" || s == "completed" { "" } else { s });
    }
    fn advance_progress(&self) {
        if let Some((label, dots)) = self.progress.get() {
            let dots = (dots + 1) % 4;
            self.progress.set(Some((label, dots)));
            self.set_status_message(&format!("{label}{}", ".".repeat(dots)));
        }
    }
    fn show_running_status(&self) {
        self.info(if self.history.compacting {
            "Compacting…"
        } else if self.busy && self.history.is_thinking() {
            "Thinking…"
        } else if self.busy {
            "Working…"
        } else {
            "Ready"
        });
    }
    fn set_status_message(&self, message: &str) {
        self.status_message.replace(message.into());
        self.update_status_text();
    }
    fn update_status_text(&self) {
        let status = self.status_message.borrow();
        let feedback = self.steer_feedback.get();
        if feedback.is_empty() {
            set(self.status, &status);
        } else if status.is_empty() {
            set(self.status, feedback);
        } else {
            set(self.status, &format!("{status}\t{feedback}"));
        }
    }
    fn show_steer_feedback(&self, message: &'static str) {
        self.steer_feedback.set(message);
        self.update_status_text();
        unsafe {
            if message.is_empty() {
                KillTimer(self.w, STEER_STATUS_TIMER);
            } else {
                let duration = if message == FOLLOW_UP_SENT { 6800 } else { 1800 };
                SetTimer(self.w, STEER_STATUS_TIMER, duration, None);
            }
        }
    }
    fn btn(&self, id: usize) -> H {
        self.buttons.iter().find(|(key, _)| *key == id).unwrap().1
    }
    unsafe fn layout(&self) {
        self.layout_sections(true);
    }

    unsafe fn layout_composer(&self) {
        self.layout_sections(false);
    }

    unsafe fn sidebar_list_bounds(&self, width: i32, height: i32) -> RECT {
        let full = appearance::sidebar_width(width);
        let visible = appearance::chat_sidebar_width(self.w, width);
        let top = appearance::BRAND_HEIGHT + 71;
        let bottom = height - if self.cursor.is_some() { 119 } else { 83 };
        let count = SendMessageW(self.list, LB_GETCOUNT, 0, 0).max(0) as i32;
        let row = SendMessageW(self.list, LB_GETITEMHEIGHT, 0, 0).max(1) as i32;
        let left = 10 + visible - full;
        RECT {
            left,
            top,
            right: left + full - 20,
            bottom: top + (bottom - top).min(count.saturating_mul(row)).max(1),
        }
    }

    unsafe fn resize_sidebar_list(&self) {
        if appearance::sidebar_collapsed(self.w)
            && appearance::sidebar_motion_width(self.w).unwrap_or(0) == 0
        {
            return;
        }
        let mut client: RECT = zeroed();
        GetClientRect(self.w, &mut client);
        let rect = self.sidebar_list_bounds(client.right, client.bottom);
        let mut previous: RECT = zeroed();
        GetWindowRect(self.list, &mut previous);
        MapWindowPoints(0, self.w, (&mut previous as *mut RECT).cast(), 2);
        if EqualRect(&previous, &rect) != 0 {
            return;
        }
        SetWindowPos(
            self.list,
            0,
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
            SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOREDRAW,
        );
        InvalidateRect(self.w, &previous, 0);
    }

    unsafe fn layout_sections(&self, full: bool) {
        let mut r: RECT = zeroed();
        GetClientRect(self.w, &mut r);
        let w = r.right;
        let h = r.bottom;
        if let Some((pane, ..)) = &self.settings {
            browser::show(false);
            options::layout(self.w, *pane);
            return;
        }
        let anchor = surface::ReadingPosition::save(self.output);
        let side = appearance::chat_sidebar_width(self.w, w);
        let full_sidebar = appearance::sidebar_width(w);
        let slide = side - full_sidebar;
        let animating = appearance::sidebar_motion_width(self.w).is_some();
        let collapsed = side == 0;
        let (x, width) = appearance::column(self.w, w);
        let right = x + width;
        let text_left = x + 1 + appearance::COLUMN_LEFT_PADDING;
        let mut positions = Vec::with_capacity(20);
        let mut mv = |control, x, y, width, height| {
            let mut old: RECT = zeroed();
            GetWindowRect(control, &mut old);
            MapWindowPoints(0, self.w, (&mut old as *mut RECT).cast(), 2);
            if (
                old.left,
                old.top,
                old.right - old.left,
                old.bottom - old.top,
            ) != (x, y, width, height)
            {
                positions.push((control, x, y, width, height));
            }
        };
        let mut previous_editor: RECT = zeroed();
        GetWindowRect(self.input, &mut previous_editor);
        MapWindowPoints(0, self.w, (&mut previous_editor as *mut RECT).cast(), 2);
        if full {
            let toggle = self.btn(SIDEBAR_TOGGLE);
            let caption = if collapsed {
                "Expand chat list"
            } else {
                "Collapse chat list"
            };
            if text(toggle) != caption {
                set(toggle, caption);
            }
            mv(toggle, (side - 34).max(0), (h - 32) / 2, 34, 32);
            if !collapsed {
                let (_, brand) = appearance::brand_bounds(self.w, full_sidebar);
                mv(
                    self.sidebar,
                    brand.left + slide,
                    brand.top,
                    brand.right - brand.left,
                    brand.bottom - brand.top,
                );
                mv(
                    self.search,
                    14 + slide,
                    appearance::BRAND_HEIGHT,
                    full_sidebar - 28,
                    29,
                );
                mv(
                    self.btn(SIDEBAR_NEW_CHAT),
                    10 + slide,
                    appearance::BRAND_HEIGHT + 35,
                    full_sidebar - 20,
                    30,
                );
                let list = self.sidebar_list_bounds(w, h);
                mv(
                    self.list,
                    list.left,
                    list.top,
                    list.right - list.left,
                    list.bottom - list.top,
                );
                mv(self.btn(MORE), 14 + slide, h - 112, full_sidebar - 28, 27);
                mv(
                    self.project_label,
                    14 + slide,
                    h - 77,
                    full_sidebar - 28,
                    25,
                );
                mv(self.usage, 14 + slide, h - 41, full_sidebar - 69, 30);
                mv(
                    self.btn(OPTIONS),
                    10 + (full_sidebar - 59) * side / full_sidebar,
                    h - 42,
                    34,
                    34,
                );
            } else {
                mv(self.btn(OPTIONS), 10, h - 42, 34, 34);
            }
            let notice_width = if self.question_panel.notice_visible() {
                164
            } else {
                0
            };
            mv(self.heading, x + 1, 49, width - 2 - notice_width, 36);
            mv(
                self.title_edit,
                text_left,
                49,
                (right - 13 - text_left).max(1),
                32,
            );
            mv(self.status, text_left, h - 36, (right - 13 - text_left).max(1), 24);
        }
        let top = TRANSCRIPT_TOP;
        let chip_space = self.attachment_space;
        let editor_top = h - COMPOSER_BOTTOM - self.composer_height;
        let question_height = self.question_panel.visible_height(h);
        let transcript_bottom = if question_height > 0 {
            h - 40 - question_height - COMPOSER_GAP
        } else {
            editor_top - COMPOSER_GAP - chip_space
        };
        let transcript_width = browser::layout(side, top, w - side, transcript_bottom - top);
        mv(
            self.output,
            side,
            top,
            transcript_width,
            (transcript_bottom - top).max(1),
        );
        mv(
            self.btn(JUMP_LATEST),
            side + (transcript_width - 142) / 2,
            transcript_bottom - 37,
            142,
            30,
        );
        let chip_width = ((width - 38) / CHIP_LIMIT as i32).clamp(76, 200);
        let chip_height = (chip_space - 9).max(1);
        let mut chip_left = x + 12;
        for i in 0..CHIP_LIMIT {
            let chip = self.btn(CHIP_BASE + i);
            let width = images::chip(chip).map_or(chip_width, |preview| {
                preview.composer_tile_width(chip_width, chip_height)
            });
            mv(
                chip,
                chip_left,
                editor_top - chip_space + 3,
                width,
                chip_height,
            );
            chip_left += width + 6;
        }

        mv(
            self.input,
            x + 1,
            editor_top,
            width - 2,
            self.composer_height,
        );
        if full {
            let toolbar_y = h - 76;
            mv(self.btn(PLUS), x + 4, toolbar_y, 30, 30);
            for (control, rect) in self.model_rects(width, right, toolbar_y) {
                mv(
                    control,
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                );
            }
            mv(self.btn(TURN_ACTION), right - 49, toolbar_y - 2, 34, 34);
        }
        let flags = SWP_NOZORDER
            | SWP_NOACTIVATE
            | SWP_NOCOPYBITS
            | if !full || animating { SWP_NOREDRAW } else { 0 };
        let mut batch = BeginDeferWindowPos(positions.len() as i32);
        for &(control, x, y, width, height) in &positions {
            if batch == 0 {
                break;
            }
            batch = DeferWindowPos(batch, control, 0, x, y, width, height, flags);
        }
        if batch == 0 || EndDeferWindowPos(batch) == 0 {
            for &(control, x, y, width, height) in &positions {
                SetWindowPos(control, 0, x, y, width, height, flags);
            }
        }
        if full {
            // Reveal children only after their new positions are in place.
            for (control, visible) in [
                (self.sidebar, !collapsed),
                (self.search, !collapsed),
                (self.btn(SIDEBAR_NEW_CHAT), !collapsed),
                (self.list, !collapsed),
                (self.project_label, !collapsed),
                (self.usage, !collapsed),
                (self.btn(MORE), !collapsed && self.cursor.is_some()),
            ] {
                if (GetWindowLongPtrW(control, GWL_STYLE) & WS_VISIBLE as isize != 0) != visible {
                    SetWindowPos(
                        control, 0, 0, 0, 0, 0,
                        SWP_NOREDRAW | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE
                            | if visible { SWP_SHOWWINDOW } else { SWP_HIDEWINDOW },
                    );
                }
            }
        }
        self.question_panel.place(x, width, h - 40, question_height);
        if transcript_width < w - side {
            appearance::reading_column(self.output, 0, transcript_width);
        } else {
            appearance::reading_column(self.output, x + 1 - side, width - 2);
        }
        appearance::reading_column(self.input, 0, width - 2);
        anchor.restore(self.output);
        surface::sync(self.output);
        appearance::raise_sidebar_toggle(self.w);
        if full && !animating {
            RedrawWindow(
                self.w,
                std::ptr::null(),
                0,
                RDW_INVALIDATE | RDW_ALLCHILDREN | RDW_ERASE,
            );
        } else if !full {
            let dirty = RECT {
                left: side,
                right: w,
                top: (previous_editor.top.min(editor_top) - 95).max(top),
                bottom: previous_editor
                    .bottom
                    .max(editor_top + self.composer_height),
            };
            RedrawWindow(
                self.w,
                &dirty,
                0,
                RDW_INVALIDATE | RDW_NOERASE | RDW_NOCHILDREN,
            );
            for &(control, ..) in &positions {
                InvalidateRect(control, std::ptr::null(), 1);
            }
        }
    }
    unsafe fn model_rects(&self, width: i32, right: i32, y: i32) -> [(H, RECT); 2] {
        let model = self.btn(MODEL);
        let max = (width - 100).clamp(100, 250);
        let model_width =
            (appearance::text_width(model) + appearance::MODEL_CHROME_WIDTH).clamp(68, max);
        let end = right - 58;
        let start = end - model_width;
        [
            (
                model,
                RECT {
                    left: start,
                    top: y,
                    right: end,
                    bottom: y + 30,
                },
            ),
            (
                self.context,
                RECT {
                    left: start - 29,
                    top: y + 2,
                    right: start - 5,
                    bottom: y + 28,
                },
            ),
        ]
    }

    unsafe fn place_model_controls(&self) {
        if self.settings.is_some() {
            return;
        }
        let mut client: RECT = zeroed();
        GetClientRect(self.w, &mut client);
        if client.right <= 0 || client.bottom <= 0 {
            return;
        }
        let (x, width) = appearance::column(self.w, client.right);
        for (control, rect) in self.model_rects(width, x + width, client.bottom - 76) {
            let mut old: RECT = zeroed();
            GetWindowRect(control, &mut old);
            MapWindowPoints(0, self.w, (&mut old as *mut RECT).cast(), 2);
            if (old.left, old.top, old.right, old.bottom)
                != (rect.left, rect.top, rect.right, rect.bottom)
            {
                SetWindowPos(
                    control,
                    0,
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOCOPYBITS,
                );
            }
        }
    }

    unsafe fn wheel_target(&self, source: H, point: POINT) -> Option<H> {
        if self.settings.is_some()
            || GetWindowLongPtrW(self.w, GWL_STYLE) & WS_DISABLED as isize != 0
            || GetAncestor(source, GA_ROOT) != self.w
        {
            return None;
        }
        let under_pointer = |control| {
            let mut bounds: RECT = zeroed();
            GetWindowRect(control, &mut bounds) != 0
                && point.x >= bounds.left
                && point.x < bounds.right
                && point.y >= bounds.top
                && point.y < bounds.bottom
        };
        if IsWindowVisible(self.list) != 0 && under_pointer(self.list) {
            return (source != self.list).then_some(self.list);
        }
        if browser::visible_host().is_some_and(under_pointer) {
            return None;
        }
        let mut client_point = point;
        let mut client: RECT = zeroed();
        ScreenToClient(self.w, &mut client_point);
        GetClientRect(self.w, &mut client);
        if client_point.x < appearance::chat_sidebar_width(self.w, client.right)
            || client_point.x >= client.right
            || client_point.y < 0
            || client_point.y >= client.bottom
            || IsWindowVisible(self.output) == 0
        {
            return None;
        }
        if GetWindowLongPtrW(self.input, GWL_STYLE) & WS_VSCROLL as isize != 0
            && under_pointer(self.input)
        {
            return (source != self.input).then_some(self.input);
        }
        (source != self.output).then_some(self.output)
    }

    unsafe fn middle_scroll_target(&self, mut point: POINT) -> Option<H> {
        if self.settings.is_some() || IsWindowVisible(self.output) == 0 {
            return None;
        }
        let mut client: RECT = zeroed();
        let mut transcript: RECT = zeroed();
        GetClientRect(self.w, &mut client);
        GetWindowRect(self.output, &mut transcript);
        MapWindowPoints(0, self.w, (&mut transcript as *mut RECT).cast(), 2);
        ScreenToClient(self.w, &mut point);
        if (point.x >= transcript.right && point.y < transcript.bottom)
            || point.x < appearance::chat_sidebar_width(self.w, client.right)
            || point.x >= client.right
            || point.y < transcript.top
            || point.y >= client.bottom
        {
            return None;
        }
        let (column_left, column_width) = appearance::column(self.w, client.right);
        (point.y < transcript.bottom
            || point.x < column_left
            || point.x >= column_left + column_width)
            .then_some(self.output)
    }

    unsafe fn refresh_jump(&self) {
        let mut scroll: SCROLLINFO = zeroed();
        scroll.cbSize = std::mem::size_of::<SCROLLINFO>() as u32;
        scroll.fMask = SIF_RANGE | SIF_PAGE | SIF_POS;
        let visible = self.settings.is_none()
            && !self.diff_mode
            && IsWindowVisible(self.output) != 0
            && GetScrollInfo(self.output, SB_VERT, &mut scroll) != 0
            && scroll.nPage > 0
            && scroll.nPos.saturating_add(scroll.nPage as i32) + 20 < scroll.nMax;
        let button = self.btn(JUMP_LATEST);
        if visible {
            if GetWindowLongPtrW(button, GWL_STYLE) & WS_VISIBLE as isize == 0 {
                ShowWindow(button, SW_SHOWNA);
                SetWindowPos(
                    button,
                    HWND_TOP,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE,
                );
            }
        } else if GetWindowLongPtrW(button, GWL_STYLE) & WS_VISIBLE as isize != 0 {
            ShowWindow(button, SW_HIDE);
        }
    }

    fn refresh_chips(&mut self) {
        let count = self.extra.draft.items.len();
        let shown = if count > CHIP_LIMIT {
            CHIP_LIMIT - 1
        } else {
            count
        };
        let wants_images = self
            .extra
            .draft
            .items
            .iter()
            .take(shown)
            .any(|(_, item)| images::is_image(item));
        let space = if wants_images {
            56
        } else if count > 0 {
            36
        } else {
            0
        };
        let mut layout_changed = self.attachment_space != space;
        self.attachment_space = space;
        for i in 0..CHIP_LIMIT {
            let handle = self.btn(CHIP_BASE + i);
            let attachment = self.extra.draft.items.get(i);
            layout_changed |= images::set_chip(
                handle,
                if i < shown {
                    attachment.and_then(|(_, item)| images::preview(item))
                } else {
                    None
                },
            );
            let label = attachment.map(|(name, item)| {
                if i == CHIP_LIMIT - 1 && count > CHIP_LIMIT {
                    return format!("+{} attachments", count - i);
                }
                if images::is_image(item) {
                    return "Remove image".to_owned();
                }
                let mut clipped: String = name.chars().take(18).collect();
                if name.chars().nth(18).is_some() {
                    clipped.push('…');
                }
                format!("{clipped}  ×")
            });
            unsafe {
                let visible = label.is_some() && self.settings.is_none();
                if let Some(label) = label {
                    if text(handle) != label {
                        set(handle, &label);
                    }
                }
                let visible = visible && !self.question_panel.visible();
                if (GetWindowLongPtrW(handle, GWL_STYLE) & WS_VISIBLE as isize != 0) != visible {
                    ShowWindow(handle, if visible { SW_SHOWNA } else { SW_HIDE });
                }
                EnableWindow(handle, (!self.busy || self.can_follow_up()) as i32);
            }
        }
        if layout_changed {
            unsafe {
                self.layout_composer();
            }
        }
    }

    fn use_document_action(&mut self, action: document::Action) {
        match action {
            document::Action::SelectImage(id, index) => {
                let Some(gallery) = self.history.galleries.get_mut(&id) else {
                    return;
                };
                if index >= gallery.pictures.len() || index == gallery.selected {
                    return;
                }
                gallery.selected = index;
                self.dirty = true;
                self.render();
            }
            document::Action::ViewImage(_) => {}
            document::Action::OpenQuestion(item) => self.open_async_questions(&item),
            document::Action::OpenLink(url) => {
                if document::web_url(&url) {
                    let result = unsafe {
                        windows_sys::Win32::UI::Shell::ShellExecuteW(
                            self.w,
                            wide("open").as_ptr(),
                            wide(&url).as_ptr(),
                            std::ptr::null(),
                            std::ptr::null(),
                            SW_SHOWNORMAL,
                        )
                    };
                    if result <= 32 {
                        self.info("Could not open the link in your browser.");
                    }
                }
            }
            document::Action::OpenPath(path) => {
                if !file_links::open(self.w, &path) {
                    self.info(
                        "Could not open the file or folder. It may have moved or be unavailable.",
                    );
                }
            }
            document::Action::CopyCode(code) => {
                let copied = unsafe { chatmenu::copy(self.w, &code) };
                self.info(if copied {
                    "Code copied"
                } else {
                    "Clipboard unavailable."
                });
            }
            document::Action::CopyReply(reply) => {
                let copied = unsafe { chatmenu::copy(self.w, &reply) };
                self.info(if copied {
                    "Reply copied"
                } else {
                    "Clipboard unavailable."
                });
            }
            document::Action::BranchReply(turn) => {
                if !self.server.antigravity && self.online && !self.selected.is_empty() {
                    self.req(
                        Pending::Fork,
                        "thread/fork",
                        json!({"threadId":self.selected,"cwd":self.workspace,"lastTurnId":turn}),
                    );
                }
            }
            document::Action::SaveCode { code, language } => {
                match workspace::save_code(self.w, &language) {
                    Ok(Some(path)) => match std::fs::write(path, code) {
                        Ok(()) => self.info("Code saved"),
                        Err(error) => self.info(&format!("Could not save code. {error}")),
                    },
                    Ok(None) => {}
                    Err(error) => self.info(&format!("Could not open the save dialog. {error}")),
                }
            }
            document::Action::ToggleWork(id) => {
                let Some(summary) = self.history.work.get_mut(&id) else {
                    return;
                };
                summary.expanded = !summary.expanded;
                let mut scroll: POINT = unsafe { zeroed() };
                unsafe {
                    SendMessageW(
                        self.output,
                        document::GET_SCROLL_POS,
                        0,
                        (&mut scroll as *mut POINT) as isize,
                    );
                }
                self.dirty = true;
                self.render();
                unsafe {
                    SendMessageW(
                        self.output,
                        document::SET_SCROLL_POS,
                        0,
                        (&scroll as *const POINT) as isize,
                    );
                    self.refresh_jump();
                }
            }
        }
    }

    fn starting_turn(&self) -> bool {
        self.pending.values().any(|p| {
            matches!(
                p,
                Pending::Start
                    | Pending::Resume
                    | Pending::Send
                    | Pending::ResumeQueued(_)
                    | Pending::QuestionResume(_)
                    | Pending::QuestionSend(..)
            )
        })
    }

    fn can_edit_turn_options(&self) -> bool {
        !self.loading && !self.starting_turn() && !self.extra.scheduled_window
    }

    fn chat_running(&self, id: &str) -> bool {
        (id == self.selected && self.busy) || self.background.contains_key(id)
    }

    fn refresh_context(&mut self) {
        let usage = self.context_usage.get(&self.selected).copied();
        let label = usage
            .map(|(tokens, window)| {
                let percent = (tokens as f64 * 100.0 / window as f64)
                    .round()
                    .clamp(0.0, 100.0);
                format!("{percent:.0}")
            })
            .unwrap_or_default();
        let hint = usage
            .map(|(tokens, window)| {
                let used = label.parse::<u32>().unwrap_or(0);
                format!(
                    "Context window · {used}% used · {}% available ({tokens} of {window} tokens)",
                    100 - used
                )
            })
            .unwrap_or_else(|| {
                "Context window · usage appears after the model reports tokens.".into()
            });
        if text(self.context) != label {
            set(self.context, &label);
            unsafe {
                InvalidateRect(self.context, std::ptr::null(), 0);
            }
        }
        self.context_tip.update(&hint);
        unsafe {
            let enabled = !self.question_panel.visible()
                && theme::workflow(|settings| settings.context_usage);
            if (GetWindowLongPtrW(self.context, GWL_STYLE) & WS_VISIBLE as isize != 0) != enabled {
                ShowWindow(self.context, if enabled { SW_SHOWNA } else { SW_HIDE });
            }
        }
    }

    unsafe fn refresh_ui_font(&mut self) -> bool {
        let typography = theme::client(|settings| (settings.ui_face, settings.ui_font_size));
        if self.ui_typography == typography {
            return false;
        }
        let new_font = app_font(typography.0.name(), typography.1 as i32, 400);
        if new_font == 0 {
            return false;
        }
        for control in [
            self.status,
            self.search,
            self.context,
            self.list,
            self.usage,
            self.project_label,
        ]
        .into_iter()
        .chain(self.buttons.iter().map(|(_, handle)| *handle))
        {
            SendMessageW(control, WM_SETFONT, new_font as usize, 1);
        }
        DeleteObject(std::mem::replace(&mut self.font, new_font));
        self.ui_typography = typography;
        true
    }

    fn refresh_sleep_policy(&self) {
        let desired = self.remote.keeps_awake()
            || (theme::workflow(|settings| settings.prevent_sleep)
                && (self.busy || !self.background.is_empty()));
        if self.holding_awake.get() != desired {
            let flags = ES_CONTINUOUS | if desired { ES_SYSTEM_REQUIRED } else { 0 };
            if unsafe { SetThreadExecutionState(flags) } != 0 {
                self.holding_awake.set(desired);
            }
        }
    }

    fn composer_min_height() -> i32 {
        101 - 2 * (theme::font_sizes().0 as i32 + 4)
    }

    unsafe fn composer_line_height(&self) -> i32 {
        let dc = GetDC(self.input);
        if dc != 0 {
            let previous = SelectObject(dc, self.input_font);
            let mut metrics: TEXTMETRICW = zeroed();
            let measured = GetTextMetricsW(dc, &mut metrics);
            if previous != 0 {
                SelectObject(dc, previous);
            }
            ReleaseDC(self.input, dc);
            if measured != 0 {
                return (metrics.tmHeight + metrics.tmExternalLeading).max(1);
            }
        }
        theme::font_sizes().0 as i32 + 4
    }

    unsafe fn resize_composer(&mut self) {
        let mut client: RECT = zeroed();
        GetClientRect(self.w, &mut client);
        let line_height = self.composer_line_height();
        let lines = SendMessageW(self.input, EM_GETLINECOUNT, 0, 0).max(1) as i32;
        let minimum = Self::composer_min_height();
        let chip_space = self.attachment_space;
        let maximum =
            (client.bottom - COMPOSER_BOTTOM - TRANSCRIPT_TOP - COMPOSER_GAP - chip_space - 64)
                .max(minimum);
        let desired = lines
            .min(COMPOSER_MAX_LINES)
            .saturating_mul(line_height)
            .saturating_add(12)
            .max(minimum);
        let height = desired.min(maximum);
        if height != self.composer_height {
            self.composer_height = height;
            self.layout_composer();
        }
        if lines <= COMPOSER_MAX_LINES && desired <= maximum {
            let first = SendMessageW(self.input, EM_GETFIRSTVISIBLELINE, 0, 0);
            if first > 0 {
                SendMessageW(self.input, EM_LINESCROLL, 0, -first);
            }
        }
    }

    fn controls(&mut self) {
        self.sync_completion_watch();
        unsafe {
            self.resize_composer();
        }
        self.refresh_sleep_policy();
        self.refresh_context();
        self.refresh_chips();
        unsafe {
            self.refresh_jump();
        }
        unsafe {
            let can_switch = !self.starting_turn() && !self.extra.scheduled_window;
            // Keep the picker visually stable while loading chat metadata.
            // The picker handler still waits for the selected chat to be ready.
            let enabled = self.online && can_switch && !self.catalog.is_empty();
            let asking = self.question_panel.visible();
            let action = self.btn(TURN_ACTION);
            let label = if self.busy { "Stop" } else { "Send" };
            if text(action) != label {
                set(action, label);
            }
            if (GetWindowLongPtrW(self.input, GWL_STYLE) & WS_VISIBLE as isize != 0) == asking {
                ShowWindow(self.input, if asking { SW_HIDE } else { SW_SHOWNA });
            }
            for (id, h) in &self.buttons {
                if *id == JUMP_LATEST || (CHIP_BASE..CHIP_BASE + CHIP_LIMIT).contains(id) {
                    continue;
                }
                let yes = match *id {
                    TURN_ACTION if self.busy => !self.live_turn.is_empty(),
                    TURN_ACTION => {
                        self.online
                            && !self.loading
                            && (GetWindowTextLengthW(self.input) > 0
                                || !self.extra.draft.items.is_empty())
                    }
                    MODEL => enabled,
                    SIDEBAR_NEW_CHAT => self.can_new_chat(),
                    MORE => self.online && can_switch && self.cursor.is_some(),
                    _ => true,
                };
                let visible = match *id {
                    SIDEBAR_NEW_CHAT => appearance::sidebar_motion_width(self.w)
                        .map_or_else(|| !appearance::sidebar_collapsed(self.w), |width| width > 0),
                    MORE => self.cursor.is_some()
                        && appearance::sidebar_motion_width(self.w)
                            .map_or_else(|| !appearance::sidebar_collapsed(self.w), |width| width > 0),
                    PLUS | MODEL | TURN_ACTION => !asking,

                    _ => true,
                };
                if (GetWindowLongPtrW(*h, GWL_STYLE) & WS_VISIBLE as isize != 0) != visible {
                    ShowWindow(*h, if visible { SW_SHOWNA } else { SW_HIDE });
                }
                EnableWindow(*h, yes as i32);
            }
            let mut ir: RECT = zeroed();
            SendMessageW(self.input, EM_GETRECT, 0, (&mut ir as *mut RECT) as isize);
            if ir.bottom > ir.top {
                let needs_scroll = SendMessageW(self.input, EM_GETLINECOUNT, 0, 0) as i32
                    > ((ir.bottom - ir.top) / self.composer_line_height()).max(1);
                if (GetWindowLongPtrW(self.input, GWL_STYLE) & WS_VSCROLL as isize != 0)
                    != needs_scroll
                {
                    ShowScrollBar(self.input, SB_VERT, needs_scroll as i32);
                    appearance::format_composer(self.input);
                    self.resize_composer();
                }
            }
            EnableWindow(self.list, can_switch as i32);
            EnableWindow(self.heading, 1);
            EnableWindow(self.project_label, self.can_edit_turn_options() as i32);
            let readonly = self.busy && !self.can_follow_up();
            if (GetWindowLongPtrW(self.input, GWL_STYLE) & ES_READONLY as isize != 0) != readonly {
                SendMessageW(self.input, EM_SETREADONLY, readonly as usize, 0);
            }
        }
    }
    fn can_new_chat(&self) -> bool {
        self.online && !self.starting_turn() && !self.extra.scheduled_window
    }

    fn open_antigravity_window(&self, new_chat: bool) {
        let result = antigravity::executable()
            .and_then(|_| std::env::current_exe())
            .and_then(|exe| {
                let mut command = std::process::Command::new(exe);
                command.args(["--antigravity", "--workspace"]).arg(&self.workspace);
                if new_chat {
                    command.arg("--new-chat");
                }
                command.spawn()
            });
        if let Err(error) = result {
            form::message(self.w, &error.to_string(), "Antigravity", MB_OK | MB_ICONWARNING);
        }
    }

    fn refresh_view(&mut self) {
        if !self.online {
            return;
        }
        self.refresh(false);
        if !self.selected.is_empty()
            && !self.busy
            && !self.loading
            && !self.starting_turn()
            && self.writer_retry.is_none()
        {
            self.loading = true;
            self.info("Refreshing chat…");
            self.read_recent_chat();
        }
    }

    fn read_recent_chat(&mut self) {
        self.history_epoch = self.history_epoch.wrapping_add(1);
        self.history_parts = 2;
        self.req(
            Pending::Read(self.selected.clone(), self.history_epoch, false),
            "thread/read",
            json!({"threadId":self.selected,"includeTurns":false}),
        );
        self.read_turn_page(None);
    }

    fn read_turn_page(&mut self, cursor: Option<String>) {
        self.req(Pending::Turns(self.selected.clone(), self.history_epoch, cursor.is_some()),
            "thread/turns/list", json!({"threadId":self.selected,"limit":12,"itemsView":"full","sortDirection":"desc","cursor":cursor}));
    }

    fn finish_history_part(&mut self) {
        self.history_parts = self.history_parts.saturating_sub(1);
        if self.history_parts != 0 {
            return;
        }
        self.loading = false;
        if self
            .resume_bookmark
            .as_ref()
            .is_some_and(|bookmark| bookmark.chat == self.selected)
        {
            self.dirty = true;
        }
        self.info("Ready");
        self.prepare_search_jump(true);
        if let Some(prompt) = self.run_schedule.take() {
            set(self.input, &prompt);
            self.send();
            if self.extra.scheduled_window && !self.busy {
                self.finish_scheduled_run("Could not start this task");
            }
        }
    }

    fn cache_chat(&mut self, id: String, chat: RunningChat) {
        self.recent_chats.retain(|(existing, _)| *existing != id);
        self.recent_chats.push_front((id, chat));
        self.recent_chats.truncate(8);
    }

    fn refresh(&mut self, more: bool) {
        if self.pending.values().any(|p| matches!(p, Pending::List(_))) {
            return;
        }
        self.req(Pending::List(more),"thread/list",json!({"limit":60,"cursor":if more{self.cursor.clone()}else{None},"sortKey":"updated_at","currentAccountOnly":true,"modelProviders":[]}));
        if !more {
            self.refresh_limits();
        }
    }
    fn select_initial_chat(&mut self, can_fetch_more: bool) {
        if !self.initial_list {
            return;
        }
        if !self.starting_turn() {
            if let Some(id) = self.last_chat.as_ref().and_then(paths::LastChat::id) {
                if self.rows.iter().any(|(row, _)| row == id) {
                    self.select(id.to_owned());
                    return;
                }
                // Keep the same account and archive filters for chats outside the first page.
                if can_fetch_more && self.cursor.is_some() {
                    self.refresh(true);
                    return;
                }
            }
            let top = self
                .rows
                .iter()
                .find(|row| self.groups.pins.contains(&row.0) && !self.groups.closed[0])
                .or_else(|| {
                    self.rows
                        .iter()
                        .find(|row| !self.groups.pins.contains(&row.0) && !self.groups.closed[1])
                })
                .or_else(|| {
                    self.rows
                        .iter()
                        .find(|row| self.groups.pins.contains(&row.0))
                })
                .or(self.rows.first());
            if let Some((id, _)) = top {
                self.select(id.clone());
            }
        }
        self.initial_list = false;
    }

    fn save_draft_text(&mut self) {
        let draft = text(self.input);
        if draft.is_empty() {
            self.drafts.remove(&self.selected);
        } else {
            self.drafts.insert(self.selected.clone(), draft);
        }
    }

    fn load_resume(&mut self, file: std::path::PathBuf) {
        let snapshot = resume::load(&file);
        unsafe {
            appearance::set_sidebar_collapsed(self.w, snapshot.sidebar_collapsed);
        }
        self.drafts = snapshot.drafts;
        self.extra.restore_drafts(snapshot.extras);
        self.resume_bookmark = snapshot.bookmark;
        self.resume_file = Some(file);
        if let Some(draft) = self.drafts.get("") {
            set(self.input, draft);
        }
    }

    fn save_resume(&mut self) -> std::io::Result<()> {
        let Some(file) = self.resume_file.clone() else {
            return Ok(());
        };
        self.save_draft_text();
        let bookmark = if self.selected.is_empty() || self.loading || self.diff_mode {
            self.resume_bookmark.clone()
        } else {
            self.history.visible_span().and_then(|(first, last)| {
                unsafe { surface::ReadingPosition::save(self.output) }
                    .bookmark()
                    .map(|character| resume::Bookmark {
                        chat: self.selected.clone(),
                        first: first.into(),
                        last: last.into(),
                        character,
                    })
            })
        };
        resume::save(
            &file,
            &self.drafts,
            self.extra.draft_snapshot(&self.selected),
            bookmark,
            appearance::sidebar_collapsed(self.w),
        )
    }

    fn unfinished_work(&self) -> bool {
        self.busy
            || self.starting_turn()
            || !self.background.is_empty()
            || !self.followups.is_empty()
            || self
                .pending
                .values()
                .any(|request| matches!(request, Pending::Steer(..) | Pending::Queued(..)))
    }

    fn select(&mut self, id: String) {
        if self.starting_turn() {
            return;
        }
        let cleared_next = self.completed_chats.remove(&id);
        if !id.is_empty() && id == self.selected {
            if cleared_next {
                self.rebuild_list();
            }
            return;
        }
        self.cancel_writer_retry();
        self.show_steer_feedback("");
        self.search_jump = None;
        self.search_occurrences.clear();
        unsafe { browser::close(); self.layout(); }
        self.initial_list = false;
        self.history_epoch = self.history_epoch.wrapping_add(1);
        if self.busy && !self.selected.is_empty() {
            self.background.insert(
                self.selected.clone(),
                RunningChat {
                    history: std::mem::take(&mut self.history),
                    turn: std::mem::take(&mut self.live_turn),
                    diff: std::mem::take(&mut self.live_diff),
                    workspace: self.workspace.clone(),
                    inherited: self.inherited.clone(),
                },
            );
        }
        self.extra.switch_chat(&self.selected, &id);
        if self.resumed && !self.selected.is_empty() && !self.busy {
            self.req(
                Pending::Release,
                "thread/unsubscribe",
                json!({"threadId":self.selected}),
            );
        }
        if !self.busy && !self.loading && !self.selected.is_empty() {
            let chat = RunningChat {
                history: std::mem::take(&mut self.history),
                turn: String::new(),
                diff: self.live_diff.clone(),
                workspace: self.workspace.clone(),
                inherited: self.inherited.clone(),
            };
            self.cache_chat(self.selected.clone(), chat);
        }
        self.save_draft_text();
        self.selected = id.clone();
        if let Some(last_chat) = &mut self.last_chat {
            last_chat.remember(&id);
        }
        self.scroll_to_end = true;
        self.inherited = Choice::default();
        self.choice = if id.is_empty() {
            self.new_choice.clone()
        } else {
            Choice::load(&id).unwrap_or_default()
        };
        self.resumed = false;
        self.busy = false;
        self.live_turn.clear();
        self.live_diff.clear();
        self.history = History {
            shown: 24,
            ..Default::default()
        };
        self.dirty = true;
        self.loading = !id.is_empty();
        set(
            self.input,
            self.drafts.get(&id).map(String::as_str).unwrap_or(""),
        );
        if id.is_empty() {
            self.sync_pickers();
            set(self.heading, "New chat");
            self.set_folder(&theme::workflow(|settings| settings.workspace.clone()));
            self.info("Ready");
        } else if let Some(run) = self.background.remove(&id) {
            self.history = run.history;
            self.live_turn = run.turn;
            self.live_diff = run.diff;
            self.inherited = run.inherited;
            self.set_folder(&run.workspace);
            self.busy = true;
            self.loading = false;
            self.resumed = true;
            if let Some((_, title)) = self.rows.iter().find(|(key, _)| key == &id) {
                set(self.heading, title);
            }
            self.sync_pickers();
            self.show_running_status();
        } else {
            if let Some((_, preview)) = self
                .recent_chats
                .iter()
                .position(|(chat, _)| *chat == id)
                .and_then(|i| self.recent_chats.remove(i))
            {
                self.history = preview.history;
                self.live_diff = preview.diff;
                self.inherited = preview.inherited;
                self.set_folder(&preview.workspace);
                self.sync_pickers();
            }
            if let Some((_, title)) = self.rows.iter().find(|(chat, _)| *chat == id) {
                set(self.heading, title);
            }
            self.info("Loading chat…");
            self.read_recent_chat();
        }
        if cleared_next {
            self.rebuild_list();
        }
    }
    fn acknowledge_completions(&mut self) {
        if COMPLETION_ACKNOWLEDGED.replace(false) && self.completed_chats.remove(&self.selected) {
            self.rebuild_list();
        }
    }

    fn focus_composer_for_selected_row(&self, row: usize) {
        if self.extra.scheduled_window
            || self
                .rows
                .get(row)
                .is_none_or(|(id, _)| *id != self.selected)
        {
            return;
        }
        if self.settings.is_none() && !self.question_panel.visible() {
            unsafe {
                if GetFocus() == self.list {
                    SetFocus(self.input);
                    let end = GetWindowTextLengthW(self.input);
                    SendMessageW(self.input, EM_SETSEL, end as usize, end as isize);
                    SendMessageW(self.input, EM_SCROLLCARET, 0, 0);
                }
            }
        }
    }
    fn set_folder(&mut self, path: &str) {
        self.workspace = path.into();
        set(self.project_label, &footer::compact(path));
    }
    fn choose_workspace(&mut self) {
        if !self.can_edit_turn_options() {
            return;
        }
        match workspace::pick(self.w, &self.workspace, "Select workspace folder") {
            Ok(Some(path)) => self.apply_workspace(&path),
            Ok(None) => {}
            Err(e) => self.info(&format!("Folder picker: {e}")),
        }
    }
    fn apply_workspace(&mut self, path: &str) {
        if !Path::new(path).is_absolute() || !Path::new(path).is_dir() {
            self.info("Workspace folder is unavailable.");
            return;
        }
        if !self.selected.is_empty() {
            if let Err(e) = Choice::save_workspace(&self.selected, path) {
                self.info(&format!("Could not save workspace: {e}"));
                return;
            }
        }
        self.set_folder(path);
        if !self.busy {
            self.info("Ready");
        }
    }
    fn wait_for_writer(&mut self, status: &'static str) {
        self.resumed = false;
        let prompt = self.turn_params();
        let attempts = self
            .writer_retry
            .as_ref()
            .filter(|retry| retry.chat == self.selected && retry.prompt == prompt)
            .map_or(0, |retry| retry.attempts);
        if self.selected.is_empty() || attempts >= 5 {
            self.cancel_writer_retry();
            self.info(status);
            return;
        }
        self.writer_retry = Some(WriterRetry {
            chat: self.selected.clone(),
            prompt,
            attempts,
        });
        self.info(status);
        if unsafe { SetTimer(self.w, WRITER_RETRY_TIMER, WRITER_RETRY_DELAY_MS, None) } == 0 {
            self.cancel_writer_retry();
        }
    }

    fn cancel_writer_retry(&mut self) {
        self.writer_retry = None;
        unsafe {
            KillTimer(self.w, WRITER_RETRY_TIMER);
        }
    }

    fn retry_writer(&mut self) {
        unsafe {
            KillTimer(self.w, WRITER_RETRY_TIMER);
        }
        let Some(retry) = &self.writer_retry else {
            return;
        };
        if retry.chat != self.selected || retry.prompt != self.turn_params() {
            self.cancel_writer_retry();
            self.info("Retry canceled");
            return;
        }
        if !self.online || self.busy || self.loading {
            self.cancel_writer_retry();
            return;
        }
        self.writer_retry.as_mut().unwrap().attempts += 1;
        self.send();
    }

    fn start_turn(&mut self) {
        let goal = std::mem::take(&mut self.extra.draft.goal);
        if !goal.is_empty() {
            self.req(
                Pending::Goal,
                "thread/goal/set",
                json!({"threadId":self.selected,"objective":goal,"origin":"user"}),
            );
        }
        self.req(Pending::Send, "turn/start", self.turn_params());
        self.scroll_to_end = true;
        self.info("Sending…");
    }

    fn can_submit_question_answers(&self) -> bool {
        self.online
            && !self.loading
            && !self.starting_turn()
            && !self.selected.is_empty()
            && !self
                .pending
                .values()
                .any(|p| matches!(p, Pending::QuestionSteer(chat, _) if chat == &self.selected))
    }

    fn submit_question_answers(&mut self, item: &str, choices: &HashMap<String, String>) {
        if !self.can_submit_question_answers() {
            return;
        }
        let Some(questions) = self.history.async_questions.get(item) else {
            return;
        };
        let Some(reply) =
            questions::encode_replies(item, questions, choices, &self.history.question_answers)
        else {
            return;
        };
        if self.busy && !self.live_turn.is_empty() {
            self.steer_question(&reply);
            return;
        }
        if self.resumed && !self.busy {
            self.busy = true;
            self.send_question_turn(&reply);
        } else {
            let mut params = json!({"threadId":self.selected,"cwd":self.workspace});
            if Choice::workspace(&self.selected).is_some() {
                params["runtimeWorkspaceRoots"] = json!([self.workspace]);
            }
            if let Some(profile) = self.requested_permissions() {
                params["permissions"] = json!(profile);
            }
            self.req(Pending::QuestionResume(reply), "thread/resume", params);
        }
        self.info("Sending…");
    }

    fn send_question_turn(&mut self, reply: &str) {
        let mut params = self.turn_options();
        params["input"] = json!(models::prompt_input(reply, &[]));
        self.req(
            Pending::QuestionSend(self.selected.clone(), reply.to_owned()),
            "turn/start",
            params,
        );
    }
    fn steer_question(&mut self, reply: &str) {
        self.req(
            Pending::QuestionSteer(self.selected.clone(), reply.to_owned()),
            "turn/steer",
            json!({"threadId":self.selected,"expectedTurnId":self.live_turn,
                   "input":models::prompt_input(reply, &[])}),
        );
        self.show_steer_feedback("Sending answer…");
    }
    fn send(&mut self) {
        if !self.online || self.loading {
            return;
        }
        let prompt = text(self.input);
        if prompt.trim().is_empty() && self.extra.draft.items.is_empty() {
            return;
        }
        if self.busy {
            self.submit_follow_up(prompt);
            return;
        }
        self.usage_limit_notified = false;
        self.busy = true;
        if self.selected.is_empty() {
            let cwd = self.workspace.clone();
            if !Path::new(&cwd).is_absolute() || !Path::new(&cwd).is_dir() {
                self.busy = false;
                self.info("Workspace folder is unavailable. Click the path to choose another.");
                return;
            }
            let mut params = json!({"cwd":cwd,"dynamicTools":[browser::tool_spec()]});
            if let Some(model) = self.effective_model() {
                params["model"] = json!(model.key);
            }
            if let Some(profile) = self.requested_permissions() {
                params["permissions"] = json!(profile);
            }
            self.info("Sending…");
            self.req(Pending::Start, "thread/start", params);
        } else if !self.resumed {
            // The composer already loaded the recent transcript. Resuming
            // only needs metadata and live turn state to submit the draft.
            let mut params =
                json!({"threadId":self.selected,"cwd":self.workspace,"excludeTurns":true});
            if Choice::workspace(&self.selected).is_some() {
                params["runtimeWorkspaceRoots"] = json!([self.workspace]);
            }
            if let Some(profile) = self.requested_permissions() {
                params["permissions"] = json!(profile);
            }
            self.info("Sending…");
            self.req(Pending::Resume, "thread/resume", params);
        } else {
            self.start_turn();
        }
    }
    unsafe fn resize(&mut self) {
        let output = self.output;
        let width = || {
            let mut rect: RECT = zeroed();
            SendMessageW(output, EM_GETRECT, 0, (&mut rect as *mut RECT) as isize);
            rect.right - rect.left
        };
        let before = width();
        self.layout();
        if self.settings.is_none() {
            self.resize_composer();
        }
        if self.settings.is_none()
            && !self.diff_mode
            && width() != before
            && !self.history.messages.is_empty()
        {
            self.dirty = true;
            self.render();
        }
    }

    unsafe fn toggle_sidebar(&mut self) {
        appearance::reset_sidebar_hover(self.btn(SIDEBAR_TOGGLE));
        let mut client: RECT = zeroed();
        GetClientRect(self.w, &mut client);
        let from = appearance::chat_sidebar_width(self.w, client.right);
        let collapse = !appearance::sidebar_collapsed(self.w);
        appearance::set_sidebar_collapsed(self.w, collapse);
        if theme::client(|settings| settings.reduce_motion)
            || IsWindowVisible(self.w) == 0
            || SetTimer(self.w, SIDEBAR_MOTION_TIMER, 15, None) == 0
        {
            KillTimer(self.w, SIDEBAR_MOTION_TIMER);
            let motion = self.sidebar_motion.take();
            appearance::set_sidebar_motion_width(self.w, None);
            self.resize();
            if motion.is_some_and(|motion| motion.added_buffering) {
                sidebar_buffering(self.w, false);
            }
            return;
        }
        let mut format: RECT = zeroed();
        SendMessageW(self.output, EM_GETRECT, 0, &mut format as *mut _ as isize);
        let transcript_width = self
            .sidebar_motion
            .as_ref()
            .map_or(format.right - format.left, |motion| motion.transcript_width);
        let added_buffering = self.sidebar_motion.as_ref().map_or_else(
            || sidebar_buffering(self.w, true),
            |motion| motion.added_buffering,
        );
        self.sidebar_motion = Some(SidebarMotion {
            from,
            transcript_width,
            begin: std::time::Instant::now(),
            added_buffering,
        });
        appearance::set_sidebar_motion_width(self.w, Some(from));
    }

    unsafe fn animate_sidebar(&mut self, now: std::time::Instant) {
        let Some(motion) = self.sidebar_motion.as_ref() else {
            return;
        };
        let mut client: RECT = zeroed();
        GetClientRect(self.w, &mut client);
        let target = if appearance::sidebar_collapsed(self.w) {
            0
        } else {
            appearance::sidebar_width(client.right)
        };
        let progress = (now.saturating_duration_since(motion.begin).as_secs_f64() * 1000.0
            / SIDEBAR_MOTION_MS as f64)
            .min(1.0);
        let easing = progress * progress * (3.0 - 2.0 * progress);
        let width = (motion.from as f64 + (target - motion.from) as f64 * easing).round() as i32;
        let previous_width = motion.transcript_width;
        let added_buffering = motion.added_buffering;
        let moved = appearance::sidebar_motion_width(self.w) != Some(width);
        if moved {
            appearance::set_sidebar_motion_width(self.w, Some(width));
            self.layout();
        }
        if progress == 1.0 {
            if self.settings.is_none() {
                self.resize_composer();
                let mut format: RECT = zeroed();
                SendMessageW(self.output, EM_GETRECT, 0, &mut format as *mut _ as isize);
                self.dirty |= !self.diff_mode
                    && !self.history.messages.is_empty()
                    && format.right - format.left != previous_width;
            }
            self.render();
        }
        if moved || progress == 1.0 {
            RedrawWindow(
                self.w,
                std::ptr::null(),
                0,
                RDW_INVALIDATE | RDW_NOERASE | RDW_ALLCHILDREN | RDW_UPDATENOW,
            );
        }
        if progress == 1.0 {
            KillTimer(self.w, SIDEBAR_MOTION_TIMER);
            self.sidebar_motion = None;
            appearance::set_sidebar_motion_width(self.w, None);
            if added_buffering {
                sidebar_buffering(self.w, false);
            }
        }
    }

    fn render(&mut self) {
        self.acknowledge_completions();
        self.update_question_panel();
        if self.dirty {
            let s = if self.diff_mode {
                if !self.live_diff.is_empty() {
                    self.live_diff.clone()
                } else if self.history.patches.is_empty() {
                    "No file changes reported.".into()
                } else {
                    self.history
                        .patches
                        .iter()
                        .map(|p| p.1.as_str())
                        .collect::<Vec<_>>()
                        .join("\n\n")
                }
            } else {
                String::new()
            };
            let scrolling = if !self.scroll_to_end {
                unsafe { surface::pause_for_render(self.output) }
            } else {
                None
            };
            unsafe {
                let mut scroll: SCROLLINFO = zeroed();
                scroll.cbSize = std::mem::size_of::<SCROLLINFO>() as u32;
                scroll.fMask = SIF_ALL;
                let at_end = GetScrollInfo(self.output, SB_VERT, &mut scroll) == 0
                    || scroll.nPos + scroll.nPage as i32 >= scroll.nMax;
                let first = SendMessageW(self.output, EM_GETFIRSTVISIBLELINE, 0, 0);
                let before = SendMessageW(self.output, EM_GETLINECOUNT, 0, 0);
                let top = self
                    .prepend_history
                    .then(|| surface::line_top(self.output, first))
                    .flatten();
                scrollbar::begin_update(self.output, false);
                SendMessageW(self.output, WM_SETREDRAW, 0, 0);
                let (rtf, prompt_width, picture_rows, prompts_without_copy) = if self.diff_mode {
                    self.transcript_actions.clear();
                    (document::diff(&s), None, Vec::new(), Vec::new())
                } else {
                    let transcript = document::transcript(
                        self.output,
                        &self.history,
                        Path::new(&self.workspace),
                        self.search_jump.as_ref().map(|hit| hit.item.as_str()),
                        !self.server.antigravity,
                    );
                    self.transcript_actions = transcript.actions;
                    (
                        transcript.rtf,
                        transcript.prompt_width,
                        transcript.picture_rows,
                        transcript.prompts_without_copy,
                    )
                };
                surface::set_prompt_width(self.output, prompt_width);
                surface::transcript_buttons(
                    self.output,
                    self.transcript_actions
                        .iter()
                        .any(|action| matches!(action, document::Action::SaveCode { .. })),
                    self.transcript_actions
                        .iter()
                        .any(|action| matches!(action, document::Action::CopyReply(_))),
                );
                document::display(self.output, rtf);
                surface::set_prompt_images(self.output, picture_rows, prompts_without_copy);
                let restored_bookmark = !self.loading
                    && !self.diff_mode
                    && self
                        .resume_bookmark
                        .as_ref()
                        .is_some_and(|saved| saved.chat == self.selected)
                    && self.resume_bookmark.take().is_some_and(|saved| {
                        self.history.visible_span()
                            == Some((saved.first.as_str(), saved.last.as_str()))
                            && surface::ReadingPosition::restore_bookmark(
                                self.output,
                                saved.character,
                            )
                    });
                if restored_bookmark {
                    self.scroll_to_end = false;
                } else if self.prepend_history {
                    let extra = SendMessageW(self.output, EM_GETLINECOUNT, 0, 0) - before;
                    // Keep the old top line at the same pixel when history is inserted above it.
                    let line = (first + extra).max(0);
                    if !top.is_some_and(|top| surface::restore_line_top(self.output, line, top)) {
                        let current = SendMessageW(self.output, EM_GETFIRSTVISIBLELINE, 0, 0);
                        SendMessageW(self.output, EM_LINESCROLL, 0, line - current);
                    }
                } else if let Some((_, position)) = scrolling.as_ref() {
                    SendMessageW(
                        self.output,
                        document::SET_SCROLL_POS,
                        0,
                        position as *const POINT as isize,
                    );
                } else if self.scroll_to_end || at_end {
                    let end = GetWindowTextLengthW(self.output);
                    SendMessageW(self.output, EM_SETSEL, end as usize, end as isize);
                    SendMessageW(self.output, EM_SCROLLCARET, 0, 0);
                    SendMessageW(self.output, WM_VSCROLL, SB_BOTTOM as usize, 0);
                } else {
                    SendMessageW(
                        self.output,
                        EM_LINESCROLL,
                        0,
                        first - SendMessageW(self.output, EM_GETFIRSTVISIBLELINE, 0, 0),
                    );
                }
            }
            unsafe {
                let mut position: POINT = zeroed();
                SendMessageW(
                    self.output,
                    document::GET_SCROLL_POS,
                    0,
                    &mut position as *mut _ as isize,
                );
                position.x = 0;
                SendMessageW(
                    self.output,
                    document::SET_SCROLL_POS,
                    0,
                    &position as *const _ as isize,
                );
                SendMessageW(self.output, WM_SETREDRAW, 1, 0);
                let empty =
                    self.selected.is_empty() && self.history.messages.is_empty() && !self.diff_mode;
                let show = !empty && self.settings.is_none();
                if (GetWindowLongPtrW(self.output, GWL_STYLE) & WS_VISIBLE as isize != 0) != show {
                    ShowWindow(self.output, if show { SW_SHOWNA } else { SW_HIDE });
                }
                scrollbar::end_update(self.output);
                if self.shows_wallpaper != empty {
                    self.shows_wallpaper = empty;
                    self.layout();
                }
                if empty {
                    InvalidateRect(self.w, std::ptr::null(), 0);
                }
                surface::sync(self.output);
                if let Some(hit) = &self.search_jump {
                    if document::reveal_search_hit(self.output, text(self.search).trim(), hit.occurrence) {
                        self.search_jump = None;
                    }
                }
                InvalidateRect(self.output, std::ptr::null(), 0);
                if let Some((motion, previous)) = scrolling {
                    surface::resume_after_render(self.output, motion, previous);
                }
            }
            self.scroll_to_end = false;
            self.prepend_history = false;
            self.dirty = false;
        }
        self.controls();
        if let Some((pane, ..)) = &self.settings {
            unsafe {
                options::layout(self.w, *pane);
            }
        }
    }
    fn action(&mut self, id: usize, notify: u32) {
        match id {
            browser::FIRST..=browser::LAST if notify == 0 => unsafe {
                browser::command(id);
                if id == browser::LAST { self.resize(); }
            },
            SIDEBAR_TOGGLE => unsafe { self.toggle_sidebar() },
            question_panel::REOPEN => self.reopen_questions(),
            JUMP_LATEST => unsafe {
                SendMessageW(self.output, WM_VSCROLL, SB_BOTTOM as usize, 0);
                self.refresh_jump();
            },
            id if (CHIP_BASE..CHIP_BASE + CHIP_LIMIT).contains(&id)
                && (!self.busy || self.can_follow_up()) =>
            {
                let index = id - CHIP_BASE;
                if index == CHIP_LIMIT - 1 && self.extra.draft.items.len() > CHIP_LIMIT {
                    unsafe {
                        self.manage_attachments();
                    }
                } else if index < self.extra.draft.items.len() {
                    self.extra.draft.items.remove(index);
                }
            }
            SIDEBAR_SEARCH if notify == EN_CHANGE => {
                self.remote_matches.clear();
                self.search_occurrences.clear();
                self.search_jump = None;
                self.rebuild_list();
                unsafe {
                    self.layout();
                    SetTimer(self.w, SEARCH_TIMER, 275, None);
                }
            }
            PLUS => unsafe { self.plus_menu() },
            MODEL => unsafe { self.pick_settings() },
            INPUT_ID
                if notify == EN_CHANGE
                    && self
                        .writer_retry
                        .as_ref()
                        .is_some_and(|retry| retry.prompt != self.turn_params()) =>
            {
                self.cancel_writer_retry();
                self.info("Ready");
            }
            WORK_LABEL => self.choose_workspace(),
            HEADING => unsafe { self.chat_menu() },
            TITLE_EDIT if notify == EN_KILLFOCUS => self.finish_title(true),
            REFRESH_CHAT => self.refresh_view(),
            NEW | SIDEBAR_NEW_CHAT if self.can_new_chat() => {
                if !self.server.antigravity && theme::client(|settings| settings.antigravity) {
                    let default = theme::client(|settings| settings.default_harness.label());
                    let field = form::Field {
                        choices: &theme::Harness::LABELS,
                        ..form::Field::text("Harness", default)
                    };
                    let Some(choice) = form::show(self.w, "New chat", vec![field]).and_then(|mut values| values.pop()) else {
                        return;
                    };
                    if choice == "Antigravity" {
                        self.open_antigravity_window(true);
                        return;
                    }
                }
                unsafe {
                    SendMessageW(self.list, LB_SETCURSEL, usize::MAX, 0);
                }
                self.select(String::new());
                unsafe {
                    SetFocus(self.input);
                }
            }
            MORE if !self.starting_turn() => self.refresh(true),
            LIST if notify == LBN_SELCHANGE
                && !self.starting_turn()
                && !self.extra.scheduled_window =>
            {
                let i = unsafe { SendMessageW(self.list, LB_GETCURSEL, 0, 0) };
                if i >= 0 {
                    self.open_sidebar_hit(unsafe { order::item(self.list, i) });
                }
            }
            DIFF => {
                self.diff_mode = !self.diff_mode;
                self.scroll_to_end = true;
                self.dirty = true;
            }
            SEND => self.send(),
            TURN_ACTION if !self.busy => self.send(),
            TURN_ACTION if !self.live_turn.is_empty() => {
                self.req(
                    Pending::Stop(self.selected.clone()),
                    "turn/interrupt",
                    json!({"threadId":self.selected,"turnId":self.live_turn}),
                );
                return;
            }
            _ => {}
        }
        self.render();
    }
    fn capture_project(&mut self, thread: &Value) {
        let id = strv(thread, "id");
        if let Some(project) = thread["projectId"]
            .as_str()
            .filter(|value| !value.is_empty())
        {
            self.chat_projects.insert(id.to_owned(), project.to_owned());
        } else {
            self.chat_projects.remove(id);
        }
    }

    fn response(&mut self, id: u64, m: &Value) {
        let Some(p) = self.pending.remove(&id) else {
            return;
        };
        match p {
            Pending::Completion(chat, epoch, turn) => {
                if chat == self.selected && epoch == self.history_epoch && !self.loading {
                    self.apply_saved_completion(&turn, &m["result"]);
                }
                return;
            }
            Pending::CompletionWatch(chat, turn) => {
                self.apply_watched_completion(&chat, &turn, &m["result"]);
                return;
            }
            Pending::Remote(request) => {
                self.remote_reply(request, m);
                return;
            }
            Pending::Archived(pane) => {
                unsafe { self.archive_reply(pane, m) };
                return;
            }
            Pending::Unarchived(pane) => {
                unsafe { self.unarchive_reply(pane, m) };
                return;
            }
            Pending::SearchOccurrences(chat, query, epoch) => {
                if chat == self.selected && epoch == self.history_epoch
                    && text(self.search).trim() == query
                {
                    self.search_occurrences = chat_search::hits(&m["result"]);
                    let hit = self.search_occurrences.iter().find(|hit| {
                        self.remote_matches.get(&chat).is_some_and(|snippet| *snippet == hit.snippet)
                    }).or_else(|| self.search_occurrences.first()).cloned();
                    if let Some(hit) = hit {
                        self.jump_to_search_hit(hit);
                    }
                    self.rebuild_list();
                    unsafe { self.resize_sidebar_list(); }
                }
                return;
            }
            Pending::SearchHistory(chat, epoch) => {
                if chat == self.selected && epoch == self.history_epoch && self.search_jump.is_some() {
                    if m["error"].is_null() {
                        self.load_search_history(&m["result"]["thread"]);
                    } else {
                        self.prepare_search_jump(false);
                    }
                }
                return;
            }
            Pending::Usage(pane, request) => {
                unsafe { self.usage_reply(pane, request, m) };
                return;
            }
            p @ (Pending::Steer(..) | Pending::Queued(_) | Pending::ResumeQueued(_)) => {
                let limited = usage_limit_error(&m["error"]) && matches!(
                    &p, Pending::Steer(chat, _) | Pending::Queued(chat) | Pending::ResumeQueued(chat)
                        if chat == &self.selected
                );
                self.follow_up_reply(p, m);
                if limited {
                    self.usage_limit_notice();
                }
                return;
            }
            _ => {}
        }
        if !m["error"].is_null() {
            if matches!(p, Pending::List(true)) && self.initial_list {
                self.select_initial_chat(false);
                self.rebuild_list();
                return;
            }
            if m["error"]["code"] == -32601
                && matches!(&p, Pending::Turns(chat, epoch, false) if *chat == self.selected && *epoch == self.history_epoch)
            {
                // Older app servers can still supply an unpaged transcript.
                self.history_epoch = self.history_epoch.wrapping_add(1);
                self.history_parts = 1;
                self.loading = true;
                self.req(
                    Pending::Read(self.selected.clone(), self.history_epoch, true),
                    "thread/read",
                    json!({"threadId": self.selected, "includeTurns": true}),
                );
                return;
            }
            if self.extra.scheduled_window
                && matches!(
                    p,
                    Pending::Init
                        | Pending::Account
                        | Pending::Read(..)
                        | Pending::Turns(..)
                        | Pending::Start
                        | Pending::Resume
                        | Pending::Send
                )
            {
                self.finish_scheduled_run("Request failed");
                return;
            }
            if matches!(
                p,
                Pending::SidebarSearch(_) | Pending::SidebarProjects | Pending::Release
            ) {
                return;
            }
            if matches!(p, Pending::Apps) {
                self.req(
                    Pending::ConnectorList(self.selected.clone()),
                    "mcpServerStatus/list",
                    json!({"serverName":"codex_apps","detail":"toolsAndAuthOnly"}),
                );
                return;
            }
            if matches!(p, Pending::Limits) {
                self.show_limits(&Value::Null);
                return;
            }
            if matches!(&p,Pending::Read(t, epoch, _) | Pending::Turns(t, epoch, _) if *t!=self.selected || *epoch!=self.history_epoch)
            {
                return;
            }
            if matches!(p, Pending::Read(..) | Pending::Turns(_, _, false)) {
                self.loading = false;
                self.history_parts = 0;
                self.sync_pickers();
            }
            if matches!(&p, Pending::Stop(id) if id != &self.selected) {
                return;
            }
            if matches!(p, Pending::Start | Pending::Resume | Pending::Send)
                || matches!(&p, Pending::QuestionSend(chat, _) if chat == &self.selected)
            {
                self.busy = false;
            }
            let fallback = match p {
                Pending::Read(..)
                | Pending::Turns(..)
                | Pending::Start
                | Pending::Resume
                | Pending::QuestionResume(..) => "Chat unavailable",
                Pending::Send | Pending::QuestionSend(..) | Pending::QuestionSteer(..) => "Send failed",
                Pending::Stop(_) => "Stop failed",
                _ => "Request failed",
            };
            let status = server_error_label(strv(&m["error"], "message"), fallback);
            if usage_limit_error(&m["error"])
                && matches!(p, Pending::Start | Pending::Resume | Pending::Send | Pending::QuestionSend(..))
            {
                self.cancel_writer_retry();
                self.usage_limit_notice();
            } else if (status == "Chat closing" && matches!(p, Pending::Resume))
                || (status == "Chat busy" && matches!(p, Pending::Resume | Pending::Send))
            {
                self.wait_for_writer(status);
            } else {
                if matches!(p, Pending::Resume | Pending::Send) {
                    self.cancel_writer_retry();
                }
                self.info(status);
            }
            self.rebuild_list();
            return;
        }
        let v = &m["result"];
        match p {
            Pending::Remote(_)
            | Pending::Archived(_)
            | Pending::Unarchived(_)
            | Pending::Usage(..) => unreachable!(),
            Pending::Init => {
                self.server.send(json!({"method":"initialized"}));
                self.req(
                    Pending::Account,
                    "account/read",
                    json!({"refreshToken":false}),
                );
            }
            Pending::Account => {
                let a = &v["account"];
                if self.server.antigravity && a["type"] == "antigravity" {
                    self.account = "Antigravity CLI".into();
                    self.online = true;
                    self.refresh(false);
                    self.req(Pending::Models, "model/list", json!({}));
                    self.info("Ready");
                    if let Some(id) = self.open_thread.take() {
                        self.select(id);
                    }
                    return;
                }
                if strv(a, "type") != "chatgpt" {
                    if self.extra.scheduled_window {
                        self.finish_scheduled_run("Sign-in required");
                    } else {
                        self.info("Sign in with ChatGPT in Settings → Account.");
                        if let Some((pane, ..)) = self.settings {
                            unsafe { options::setup_status(pane, false, "Sign in with ChatGPT to start chatting."); }
                        }
                    }
                    return;
                }
                self.account = format!("ChatGPT · {}", strv(a, "planType"));
                if let Some((pane, ..)) = self.settings.as_ref() {
                    unsafe {
                        options::refresh_account(*pane, &self.account);
                    }
                }
                self.online = true;
                self.refresh(false);
                self.refresh_remote_on_connect();
                self.usage_on_connect();
                self.req(
                    Pending::Config,
                    "config/read",
                    json!({"includeLayers":false}),
                );
                self.req(Pending::Models, "model/list", json!({"limit":100}));
                self.req(Pending::Permissions, "permissionProfile/list", json!({}));
                self.req(
                    Pending::SidebarProjects,
                    "project/list",
                    json!({"limit":200}),
                );
                self.info("Ready");
                if let Some(id) = self.open_thread.take() {
                    self.select(id);
                }
            }
            Pending::Limits => self.show_limits(v),
            Pending::LibraryConnect(_, _)
            | Pending::Library(_, _)
            | Pending::ConnectorList(_)
            | Pending::AttachChat(_, _)
            | Pending::Projects(_)
            | Pending::ProjectMoved
            | Pending::Permissions
            | Pending::Plugins
            | Pending::Apps
            | Pending::Skills
            | Pending::Goal => self.extra_result(p, v),
            Pending::Config => {
                let config = &v["config"];
                self.extra.configured = v["config"]["default_permissions"]
                    .as_str()
                    .map(String::from)
                    .unwrap_or_else(|| {
                        match strv(config, "sandbox_mode") {
                            "workspace-write" => ":workspace",
                            "danger-full-access" => ":danger-full-access",
                            _ => ":read-only",
                        }
                        .into()
                    });
                self.defaults = Choice {
                    model: strv(config, "model").into(),
                    effort: strv(config, "model_reasoning_effort").into(),
                };
                self.sync_pickers();
            }
            Pending::Models => {
                if !self.server.antigravity || self.catalog.is_empty() {
                    models::extend_catalog(&mut self.catalog, &v["data"]);
                }
                models::rank_catalog(&mut self.catalog);
                if let Some(next) = v["nextCursor"].as_str() {
                    self.req(
                        Pending::Models,
                        "model/list",
                        json!({"limit":100,"cursor":next}),
                    );
                }
                if let Some((pane, draft, ..)) = self.settings.as_mut() {
                    unsafe {
                        options::refresh_catalog(*pane, &self.catalog, draft);
                    }
                }
                self.sync_pickers();
            }
            Pending::AgentModels(chat) if chat == self.selected => {
                self.update_antigravity_models(&v["data"]);
            }
            Pending::AgentModels(_) => {}
            Pending::SidebarProjects => {
                for project in entries(&v["data"]) {
                    let id = strv(project, "id");
                    let name = strv(project, "name");
                    if !id.is_empty() && !name.is_empty() {
                        self.project_names.insert(id.to_owned(), name.to_owned());
                    }
                }
                if let Some(cursor) = v["nextCursor"].as_str() {
                    self.req(
                        Pending::SidebarProjects,
                        "project/list",
                        json!({"limit":200,"cursor":cursor}),
                    );
                }
                self.rebuild_list();
                unsafe {
                    self.layout();
                }
            }
            Pending::SidebarSearch(query) if text(self.search).trim() == query => {
                self.remote_matches.clear();
                for result in entries(&v["data"]) {
                    let thread = &result["thread"];
                    let id = strv(thread, "id");
                    if !id.is_empty() {
                        self.remote_matches.insert(id.to_owned(), chat_search::excerpt(strv(result, "snippet")));
                        self.capture_project(thread);
                        if !self.rows.iter().any(|row| row.0 == id) {
                            self.rows.push((id.to_owned(), label(thread)));
                        }
                    }
                }
                self.rebuild_list();
                unsafe {
                    self.layout();
                }
            }
            Pending::List(more) => {
                if !more {
                    let retained: Vec<_> = self
                        .rows
                        .iter()
                        .filter(|(id, _)| self.chat_running(id) || self.remote_matches.contains_key(id))
                        .cloned()
                        .collect();
                    self.rows = retained;
                }
                for t in entries(&v["data"]) {
                    self.capture_project(t);
                    let id = strv(t, "id");
                    if let Some(row) = self.rows.iter_mut().find(|r| r.0 == id) {
                        row.1 = label(t);
                    } else {
                        self.rows.push((id.into(), label(t)));
                    }
                }
                self.cursor = v["nextCursor"].as_str().map(str::to_owned);
                order::apply(&mut self.rows, &self.order);
                self.select_initial_chat(true);
                self.rebuild_list();
                unsafe {
                    self.layout();
                }
            }
            Pending::Read(id, epoch, legacy)
                if id == self.selected && epoch == self.history_epoch && self.loading =>
            {
                let t = &v["thread"];
                if self.server.antigravity {
                    self.req(Pending::AgentModels(id.clone()), "model/list", json!({"threadId":id}));
                }
                if legacy {
                    self.history = History::load(t);
                    self.scroll_to_end = true;
                    self.dirty = true;
                }
                self.inherited = Choice::from_thread(t);
                self.sync_pickers();
                self.set_folder(
                    &Choice::workspace(&self.selected).unwrap_or_else(|| strv(t, "cwd").to_owned()),
                );
                set(self.heading, &label(t));
                self.finish_history_part();
            }
            Pending::Turns(id, epoch, older)
                if id == self.selected
                    && epoch == self.history_epoch
                    && (older || self.loading) =>
            {
                let page = History::turn_page(v);
                if older {
                    self.history.prepend(page);
                    self.prepend_history = true;
                } else {
                    self.history = page;
                    self.scroll_to_end = true;
                    self.finish_history_part();
                }
                self.dirty = true;
            }
            Pending::QuestionResume(reply) => {
                let thread = &v["thread"];
                if strv(thread, "id") != self.selected {
                    return;
                }
                self.resumed = true;
                if let Some(turn) = entries(&thread["turns"])
                    .filter(|t| t["status"] == "inProgress")
                    .last()
                {
                    self.live_turn = strv(turn, "id").to_owned();
                    self.busy = true;
                }
                if self.busy || thread["status"]["type"] == "active" {
                    if self.live_turn.is_empty() {
                        self.info("The current turn could not be identified. Your answer is still selected.");
                    } else {
                        self.steer_question(&reply);
                    }
                    return;
                }
                self.busy = true;
                self.send_question_turn(&reply);
            }
            Pending::QuestionSteer(chat, reply) => {
                if chat == self.selected {
                    if let Some(answers) = questions::decode_replies(&reply) {
                        self.history.question_answers.extend(answers);
                        self.dirty = true;
                    }
                    self.show_steer_feedback("Answer sent");
                }
            }
            Pending::QuestionSend(chat, reply) => {
                if chat != self.selected {
                    return;
                }
                if let Some(answers) = questions::decode_replies(&reply) {
                    self.history.question_answers.extend(answers);
                    self.dirty = true;
                }
                self.live_turn = strv(&v["turn"], "id").into();
                if self.busy {
                    self.show_running_status();
                }
            }
            Pending::Start | Pending::Resume => {
                let t = &v["thread"];
                let id = strv(t, "id");
                if id.is_empty() || (!self.selected.is_empty() && self.selected != id) {
                    self.busy = false;
                    self.info("Unexpected thread response");
                    return;
                }
                if self.selected.is_empty() {
                    if self.choice != Choice::default() {
                        if let Err(e) = self.choice.save(id) {
                            self.info(&format!("Could not save chat settings: {e}"));
                        }
                    }
                    self.new_choice = Choice::new_chat();
                    self.drafts.remove("");
                }
                self.selected = id.into();
                if self.server.antigravity {
                    self.req(Pending::AgentModels(id.into()), "model/list", json!({"threadId":id}));
                }
                if let Some(last_chat) = &mut self.last_chat {
                    last_chat.remember(id);
                }
                self.resumed = true;
                self.inherited = Choice {
                    model: strv(v, "model").into(),
                    effort: strv(v, "reasoningEffort").into(),
                };
                self.sync_pickers();
                if t["status"]["type"] == "active"
                    || entries(&t["turns"]).any(|turn| strv(turn, "status") == "inProgress")
                {
                    self.busy = false;
                    self.resumed = false;
                    if self.extra.scheduled_window {
                        self.finish_scheduled_run("Chat already busy");
                        return;
                    }
                    self.info("Chat busy");
                    return;
                }
                if matches!(p, Pending::Start) && !t["turns"].is_null() {
                    self.history = History::load(t);
                    self.dirty = true;
                }
                self.set_folder(
                    &Choice::workspace(&self.selected).unwrap_or_else(|| strv(t, "cwd").to_owned()),
                );
                set(self.heading, &label(t));
                self.start_turn();
            }
            Pending::Send => {
                self.cancel_writer_retry();
                self.extra.sent();
                self.live_turn = strv(&v["turn"], "id").into();
                if !self.rows.iter().any(|(id, _)| id == &self.selected) {
                    self.rows
                        .insert(0, (self.selected.clone(), text(self.heading)));
                    if !self.groups.pins.contains(&self.selected) {
                        self.groups.closed[1] = false;
                    }
                }
                self.rebuild_list();
                set(self.input, "");
                self.drafts.remove(&self.selected);
                if self.busy {
                    self.show_running_status();
                }
            }
            Pending::Rename(id, name) => {
                if id == self.selected {
                    set(self.heading, &name)
                }
                if let Some(row) = self.rows.iter_mut().find(|row| row.0 == id) {
                    row.1 = name;
                }
                self.rebuild_list();
            }
            Pending::Remove(id) => {
                if self.selected == id {
                    self.select(String::new())
                }
                self.refresh(false);
            }
            Pending::Fork => {
                let id = strv(&v["thread"], "id");
                if !id.is_empty() {
                    self.select(id.into());
                    self.refresh(false);
                }
            }
            Pending::BranchPoints(chat) if self.selected == chat => self.choose_branch_point(&chat, v),
            Pending::BranchPoints(_) => {}
            Pending::Release => {}
            Pending::Stop(id) if id == self.selected && self.busy => self.info("Stopping…"),
            _ => {}
        }
    }
    fn update_completion_badge(&mut self, thread: &str, completed: bool) {
        if completed {
            self.completed_chats.insert(thread.to_owned());
        }
        self.rebuild_list();
    }

    fn update_antigravity_models(&mut self, data: &Value) {
        let mut catalog = Vec::new();
        models::extend_catalog(&mut catalog, data);
        if !catalog.is_empty() {
            self.catalog = catalog;
            self.sync_pickers();
        }
    }

    fn event(&mut self, m: Value) {
        if m["method"].is_null() {
            if let Some(id) = m["id"].as_u64() {
                self.response(id, &m)
            }
            return;
        }
        let method = strv(&m, "method");
        let p = &m["params"];
        if self.server.antigravity && method == "antigravity/models" {
            if p["threadId"] == self.selected {
                self.update_antigravity_models(&p["data"]);
            }
            return;
        }
        if self.server.antigravity && method == "antigravity/permission" {
            let chat = format!("agy-{}", strv(p, "sessionId"));
            let tool = &p["toolCall"];
            let details = format!(
                "{}\r\n\r\n{}",
                strv(tool, "title"),
                tool["rawInput"].to_string().chars().take(1200).collect::<String>(),
            );
            let active = self.chat_running(&chat);
            let allow = entries(&p["options"]).find(|choice| choice["kind"] == "allow_once");
            let deny = entries(&p["options"]).find(|choice| choice["kind"] == "reject_once");
            let selected = if active && allow.is_some()
                && form::confirm_with_title(self.w, "Antigravity permission", &details, "Allow once")
            {
                allow
            } else {
                deny
            };
            let outcome = selected.and_then(|choice| choice["optionId"].as_str())
                .map_or_else(|| json!({"outcome":"cancelled"}), |option| json!({"outcome":"selected","optionId":option}));
            self.server.send(json!({"id":m["id"],"result":{"outcome":outcome}}));
            return;
        }
        if method == "item/tool/call" && strv(p, "tool") == browser::TOOL && !m["id"].is_null() {
            if let Some(sender) = self.server.responder() {
                let permitted = !self.extra.scheduled_window && !self.selected.is_empty()
                    && strv(p, "threadId") == self.selected && self.settings.is_none();
                unsafe { browser::tool_call(sender, m["id"].clone(), &p["arguments"], permitted); }
            }
            return;
        }
        if method == "serverRequest/resolved" {
            self.question_panel.resolve_live(&p["requestId"]);
            return;
        }
        if method == "remoteControl/status/changed" {
            self.remote_status(p);
            return;
        }
        if method == "account/rateLimits/updated" {
            self.show_limits(p);
            return;
        }
        let thread = strv(p, "threadId");
        if method == "turn/completed" && !thread.is_empty() {
            if !self.accept_turn_completion(thread, strv(&p["turn"], "id")) {
                return;
            }
            self.question_panel.clear_live(Some(thread));
        }
        let completed = method == "turn/completed" && strv(&p["turn"], "status") == "completed";
        if completed
            && !thread.is_empty()
            && !strv(&p["turn"], "id").is_empty()
            && !self.extra.scheduled_window
            && (thread == self.selected
                || self.background.contains_key(thread)
                || self.rows.iter().any(|(id, _)| id == thread))
        {
            unsafe { notifications::completed(self.w) };
        }
        if method == "turn/started" && !thread.is_empty() {
            if self.turn_already_finished(thread, strv(&p["turn"], "id")) {
                return;
            }
            self.completed_chats.remove(thread);
        }
        if method == "thread/tokenUsage/updated" && self.chat_running(thread) {
            let usage = &p["tokenUsage"];
            if let (Some(tokens), Some(window)) = (
                usage["last"]["totalTokens"].as_u64(),
                usage["modelContextWindow"]
                    .as_u64()
                    .filter(|value| *value > 0),
            ) {
                self.context_usage
                    .insert(thread.to_owned(), (tokens, window));
            }
            return;
        }
        if !m["id"].is_null() {
            let result = match method {
                "item/tool/requestUserInput" => {
                    if !self.extra.scheduled_window
                        && self.question_panel.offer_live(thread, &m["id"], p)
                    {
                        return;
                    }
                    json!({"answers":{}})
                }
                "item/commandExecution/requestApproval" | "item/fileChange/requestApproval" => {
                    let allow = if !self.extra.scheduled_window
                        && !thread.is_empty()
                        && self.chat_running(thread)
                    {
                        let workspace = self
                            .background
                            .get(thread)
                            .map_or(&self.workspace, |run| &run.workspace);
                        let title = self
                            .rows
                            .iter()
                            .find(|(id, _)| id == thread)
                            .map_or("Codex chat", |(_, title)| title);
                        if theme::client(|settings| settings.permission_notifications) {
                            unsafe {
                                notifications::permission(self.w);
                            }
                        }
                        let detail = format!(
                            "{}\n{}\nWorkspace: {}\n\n{}",
                            title,
                            method,
                            workspace,
                            serde_json::to_string_pretty(p).unwrap_or_default()
                        );
                        form::message(
                            self.w,
                            &detail,
                            "Allow this action once?",
                            MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
                        ) == IDYES
                    } else {
                        false
                    };
                    json!({"decision":if allow{"accept"}else{"decline"}})
                }
                _ => {
                    self.server.send(json!({"id":m["id"],"error":{"code":-32601,"message":"This request needs a client that supports this interaction."}}));
                    self.info(&format!("Unsupported interaction: {method}"));
                    return;
                }
            };
            self.server.send(json!({"id":m["id"],"result":result}));
            return;
        }
        if thread != self.selected {
            if method == "turn/completed" && self.background.contains_key(thread) {
                if let Some(run) = self.background.get_mut(thread) {
                    run.history.complete_turn(&p["turn"]);
                }
                if completed && self.start_follow_up(thread) {
                    return;
                }
                if let Some(run) = self.background.remove(thread) {
                    self.cache_chat(thread.to_owned(), run);
                }
                self.req(
                    Pending::Release,
                    "thread/unsubscribe",
                    json!({"threadId":thread}),
                );
                self.schedule_idle_release();
                self.update_completion_badge(thread, completed);
                self.refresh(false);
            } else if let Some(run) = self.background.get_mut(thread) {
                run.update(method, p);
            } else if completed && self.rows.iter().any(|(id, _)| id == thread) {
                self.update_completion_badge(thread, true);
            }
            return;
        }
        if thread.is_empty() {
            return;
        }
        match method {
            "turn/started" => {
                self.live_turn = strv(&p["turn"], "id").into();
                self.live_diff.clear();
                self.history.begin_turn();
                self.busy = true;
                self.show_running_status();
                self.rebuild_list();
            }
            "item/agentMessage/delta" => {
                let was_thinking = self.history.is_thinking();
                History::track_item(&mut self.history.working_items, strv(p, "itemId"));
                self.history
                    .update(strv(p, "itemId"), "Codex", strv(p, "delta"), true);
                if was_thinking {
                    self.show_running_status();
                }
                self.dirty = true;
            }
            "item/reasoning/summaryTextDelta" | "item/reasoning/textDelta" | "item/reasoning/summaryPartAdded" => {
                let was_thinking = self.history.is_thinking();
                History::track_item(&mut self.history.reasoning_items, strv(p, "itemId"));
                if was_thinking != self.history.is_thinking() {
                    self.show_running_status();
                }
            }
            "item/started" => {
                let previous = (self.history.compacting, self.history.is_thinking());
                self.history.start_item(&p["item"]);
                if previous != (self.history.compacting, self.history.is_thinking()) {
                    self.show_running_status();
                }
            }
            "item/completed" => {
                let previous = (self.history.compacting, self.history.is_thinking());
                let turn = p["turnId"].as_str().unwrap_or(&self.live_turn);
                self.history.generated_image(turn, &p["item"]);
                self.history.live_item(&p["item"]);
                if previous != (self.history.compacting, self.history.is_thinking()) {
                    self.show_running_status();
                }
                self.dirty = true;
            }
            "turn/diff/updated" => {
                self.live_diff = strv(p, "diff").into();
                self.dirty |= self.diff_mode;
            }
            "turn/completed" => {
                self.busy = false;
                if self.steer_feedback.get() != FOLLOW_UP_SENT {
                    self.show_steer_feedback("");
                }
                self.live_turn.clear();
                let t = &p["turn"];
                self.history.complete_turn(t);
                self.dirty = true;
                if completed {
                    if self.loading {
                        self.read_recent_chat();
                    } else {
                        self.check_saved_completion(strv(t, "id"));
                    }
                }
                if completed && self.start_follow_up(thread) {
                    self.rebuild_list();
                    return;
                }
                if std::mem::take(&mut self.resumed) {
                    self.req(
                        Pending::Release,
                        "thread/unsubscribe",
                        json!({"threadId": self.selected}),
                    );
                }
                self.schedule_idle_release();
                self.update_completion_badge(thread, completed);
                let why = strv(&t["error"], "message");
                if usage_limit_error(&t["error"]) {
                    self.usage_limit_notice();
                } else if self.queued_count() != 0 {
                    self.info("Follow-ups paused");
                } else {
                    self.info(if why.is_empty() {
                        match strv(t, "status") {
                            "interrupted" => "Interrupted",
                            "failed" => "Turn failed",
                            status => status,
                        }
                    } else {
                        server_error_label(why, "Turn failed")
                    });
                }
                self.refresh(false);
                if self.extra.scheduled_window {
                    self.finish_scheduled_run(if why.is_empty() {
                        strv(t, "status")
                    } else {
                        "Turn failed"
                    });
                }
            }
            "error" if usage_limit_error(&p["error"]) && p["willRetry"] != true => self.usage_limit_notice(),
            "error" => self.info(server_error_label(strv(&p["error"], "message"), "Turn failed")),
            _ => {}
        }
    }
    fn finish_scheduled_run(&mut self, status: &str) {
        if let Some(id) = self
            .schedule_id
            .as_deref()
            .filter(|id| schedule::valid_id(id))
        {
            if let Ok(folder) = paths::chat_settings() {
                let _ = std::fs::create_dir_all(&folder);
                let _ = std::fs::write(folder.join(format!("schedule-{id}-last-run.txt")), status);
            }
        }
        self.run_schedule = None;
        self.busy = false;
        unsafe {
            PostMessageW(self.w, notifications::QUIT, 0, 0);
        }
    }

    fn start_standalone_schedule(&mut self) {
        if !self.extra.scheduled_window
            || !self.online
            || self.loading
            || self.open_thread.is_some()
            || !self.selected.is_empty()
            || self
                .pending
                .values()
                .any(|p| matches!(p, Pending::Config | Pending::Models | Pending::Permissions))
        {
            return;
        }
        if let Some(prompt) = self.run_schedule.take() {
            set(self.input, &prompt);
            self.send();
            if !self.busy {
                self.finish_scheduled_run("Could not start this task");
            }
        }
    }
    fn tick(&mut self) {
        self.acknowledge_completions();
        let mut changed = false;
        for index in 0..250 {
            let Ok(e) = self.server.events.try_recv() else {
                break;
            };
            if index == 249 {
                unsafe {
                    PostMessageW(self.w, SERVER_READY, 0, 0);
                }
            }
            changed = true;
            match e {
                Ok(m) => self.event(m),
                Err(_) => {
                    self.online = false;
                    self.cancel_writer_retry();
                    self.question_panel.clear_live(None);
                    self.reset_remote();
                    self.recent_chats.clear();
                    self.busy = false;
                    self.background.clear();
                    self.live_turn.clear();
                    if self.extra.scheduled_window {
                        self.finish_scheduled_run("App server disconnected");
                    } else {
                        self.info("Server disconnected");
                    }
                }
            }
        }
        if changed {
            self.start_standalone_schedule();
            self.render()
        }
    }
}
unsafe extern "system" fn proc(w: H, m: u32, a: usize, b: isize) -> isize {
    if m == order::drag_message() && b != 0 {
        return APP.with(|slot| {
            slot.try_borrow_mut()
                .ok()
                .and_then(|mut slot| {
                    slot.as_mut()
                        .map(|app| app.drag(&*(b as *const DRAGLISTINFO)))
                })
                .unwrap_or(0)
        });
    }
    if let Some(result) = frame::message(w, m, a, b) {
        return result;
    }
    match m {
        instance::ACTIVATE => {
            notifications::restore(w);
            if a != 0 {
                let needs_settings = APP.with(|state| {
                    state
                        .try_borrow()
                        .is_ok_and(|slot| slot.as_ref().is_some_and(|app| app.settings.is_none()))
                });
                if needs_settings {
                    PostMessageW(w, WM_COMMAND, OPTIONS, 0);
                }
                PostMessageW(w, options::SHOW_ACCOUNT_ANALYTICS, 0, 0);
            }
            0
        }
        OUTPUT_SCROLLED => {
            APP.with(|state| {
                if let Ok(state) = state.try_borrow() {
                    if let Some(app) = state.as_ref() {
                        app.refresh_jump();
                    }
                }
            });
            0
        }
        WM_NOTIFY if b != 0 && (*(b as *const NMHDR)).code == TTN_SHOW => {
            let tooltip = (*(b as *const NMHDR)).hwndFrom;
            footer::style_tip(tooltip);
            let above_pointer = APP.with(|state| {
                state.try_borrow().is_ok_and(|state| {
                    state.as_ref().is_some_and(|app| {
                        app.usage_tip.window() == tooltip || app.context_tip.window() == tooltip
                    })
                })
            });
            if above_pointer && footer::position_tip_above_pointer(tooltip) {
                1
            } else {
                0
            }
        }
        WM_NOTIFY if b != 0 && (*(b as *const NMHDR)).code == document::EN_LINK => {
            let link = &*(b as *const document::LinkNotification);
            APP.with(|state| {
                let Ok(mut state) = state.try_borrow_mut() else {
                    return 0;
                };
                let Some(app) = state.as_mut() else { return 0 };
                let Some((index, menu)) = document::clicked_action(app.output, link) else {
                    return 0;
                };
                let Some(action) = app.transcript_actions.get(index).cloned() else {
                    return 0;
                };
                if menu.is_some()
                    && !matches!(
                        action,
                        document::Action::OpenLink(_) | document::Action::OpenPath(_)
                    )
                {
                    return 0;
                }
                app.deferred_transcript_action = Some((action, menu));
                PostMessageW(w, TRANSCRIPT_ACTION, 0, 0);
                1
            })
        }
        COPY_PROMPT_AT => {
            APP.with(|slot| {
                if let Ok(state) = slot.try_borrow() {
                    if let Some(app) = state
                        .as_ref()
                        .filter(|app| app.output == b && !app.diff_mode)
                    {
                        let mut prompts = app
                            .history
                            .messages
                            .iter()
                            .skip(app.history.messages.len().saturating_sub(app.history.shown))
                            .filter(|(_, speaker, _)| speaker == "You");
                        if let Some((_, _, prompt)) = prompts.nth(a) {
                            if !prompt.trim().is_empty() && chatmenu::copy(w, prompt) {
                                app.info("Prompt copied");
                            }
                        }
                    }
                }
            });
            0
        }
        INLINE_ACTION_AT => {
            APP.with(|state| {
                if let Ok(mut state) = state.try_borrow_mut() {
                    if let Some(app) = state.as_mut() {
                        if app.output == b {
                            if let Some(action @ document::Action::ViewImage(_)) =
                                app.transcript_actions.get(a).cloned()
                            {
                                app.deferred_transcript_action = Some((action, None));
                                PostMessageW(w, TRANSCRIPT_ACTION, 0, 0);
                                return;
                            }
                            if let Some(
                                action @ (document::Action::ToggleWork(_)
                                | document::Action::CopyCode(_)
                                | document::Action::CopyReply(_)
                                | document::Action::BranchReply(_)
                                | document::Action::SelectImage(..)
                                | document::Action::SaveCode { .. }),
                            ) = app.transcript_actions.get(a).cloned()
                            {
                                app.use_document_action(action);
                            }
                        }
                    }
                }
            });
            0
        }
        TRANSCRIPT_ACTION => {
            let pending = APP.with(|state| {
                state
                    .try_borrow_mut()
                    .ok()?
                    .as_mut()?
                    .deferred_transcript_action
                    .take()
            });
            let Some((action, menu)) = pending else {
                return 0;
            };
            if let document::Action::ViewImage(id) = &action {
                let album = APP.with(|state| {
                    let state = state.borrow();
                    let album = state.as_ref()?.history.galleries.get(id)?;
                    Some((album.pictures.clone(), album.selected))
                });
                if let Some((pictures, selected)) = album {
                    let index = gallery::open(w, pictures, selected);
                    APP.with(|state| {
                        if let Some(app) = state.borrow_mut().as_mut() {
                            app.use_document_action(document::Action::SelectImage(
                                id.clone(),
                                index,
                            ));
                        }
                    });
                }
                return 0;
            }
            if let (document::Action::OpenLink(url), None) = (&action, menu) {
                // The modal loop can dispatch chat events. Keep APP unborrowed while it is open.
                if !document::web_url(url) || !form::confirm_link(w, url) {
                    return 0;
                }
            }
            APP.with(|state| {
                if let Ok(mut state) = state.try_borrow_mut() {
                    if let Some(app) = state.as_mut() {
                        if let Some(point) = menu {
                            app.document_context_menu(action, point);
                        } else {
                            app.use_document_action(action);
                        }
                    }
                }
            });
            0
        }
        transcript_menu::DOWNLOAD_DONE => {
            APP.with(|state| {
                if let Ok(state) = state.try_borrow() {
                    if let Some(app) = state.as_ref() {
                        app.info(if a == 0 {
                            "Could not save the link."
                        } else {
                            "Link downloaded."
                        });
                    }
                }
            });
            0
        }
        WM_TIMER if a == SIDEBAR_MOTION_TIMER => {
            APP.with(|slot| {
                if let Ok(mut slot) = slot.try_borrow_mut() {
                    if let Some(app) = slot.as_mut() {
                        app.animate_sidebar(std::time::Instant::now());
                    }
                }
            });
            0
        }
        WM_TIMER if a == STEER_STATUS_TIMER => {
            APP.with(|slot| {
                if let Ok(slot) = slot.try_borrow() {
                    if let Some(app) = slot.as_ref() {
                        app.show_steer_feedback("");
                    }
                }
            });
            0
        }
        WM_TIMER if a == window_placement::STARTUP_RAISE_TIMER => {
            window_placement::finish_launch_raise(w);
            0
        }
        WM_ACTIVATE if a & 0xffff == WA_INACTIVE as usize => {
            window_placement::finish_launch_raise(w);
            DefWindowProcW(w, m, a, b)
        }
        WM_ACTIVATE => {
            PostMessageW(w, WINDOW_REACTIVATED, 0, 0);
            DefWindowProcW(w, m, a, b)
        }
        WINDOW_REACTIVATED => {
            APP.with(|slot| {
                if let Ok(mut slot) = slot.try_borrow_mut() {
                    if let Some(app) = slot.as_mut() {
                        app.tick();
                        InvalidateRect(app.output, std::ptr::null(), 0);
                        let turn = app.live_turn.clone();
                        app.check_saved_completion(&turn);
                    }
                }
            });
            0
        }
        WM_TIMER if a == PROGRESS_TIMER => {
            APP.with(|slot| {
                if let Ok(slot) = slot.try_borrow() {
                    if let Some(app) = slot.as_ref() {
                        app.advance_progress();
                    }
                }
            });
            0
        }
        WM_TIMER if a == COMPLETION_WATCH_TIMER => {
            APP.with(|slot| {
                if let Ok(mut slot) = slot.try_borrow_mut() {
                    if let Some(app) = slot.as_mut() {
                        app.probe_running_completions();
                    }
                }
            });
            0
        }
        WM_TIMER if a == SEARCH_TIMER => {
            KillTimer(w, SEARCH_TIMER);
            APP.with(|state| {
                if let Ok(mut state) = state.try_borrow_mut() {
                    if let Some(app) = state.as_mut() {
                        let query = text(app.search).trim().to_owned();
                        if app.online && !query.is_empty() {
                            app.req(
                                Pending::SidebarSearch(query.clone()),
                                "thread/search",
                                json!({"searchTerm":query,"limit":60,"currentAccountOnly":true}),
                            );
                        }
                    }
                }
            });
            0
        }

        HISTORY_UP => {
            APP.with(|s| {
                if let Ok(mut a) = s.try_borrow_mut() {
                    if let Some(a) = a.as_mut() {
                        if !a.diff_mode
                            && !a.loading
                            && SendMessageW(a.output, EM_GETFIRSTVISIBLELINE, 0, 0) < 2
                        {
                            if a.history.shown < a.history.messages.len() {
                                a.history.shown += 24;
                                a.prepend_history = true;
                                a.dirty = true;
                                a.render();
                            } else if let Some(cursor) = a.history.older_cursor.clone() {
                                if !a.pending.values().any(|p| matches!(p, Pending::Turns(id, epoch, true) if *id == a.selected && *epoch == a.history_epoch)) {
                                    a.read_turn_page(Some(cursor));
                                }
                            }
                        }
                    }
                }
            });
            0
        }
        order::FOCUS_COMPOSER => {
            APP.with(|state| {
                if let Ok(state) = state.try_borrow() {
                    if let Some(app) = state.as_ref() {
                        if a as H == app.list {
                            app.focus_composer_for_selected_row(b as usize);
                        }
                    }
                }
            });
            0
        }
        order::TOGGLE_GROUP | WM_CONTEXTMENU => {
            if m == WM_CONTEXTMENU && GetDlgCtrlID(a as H) != LIST as i32 {
                return DefWindowProcW(w, m, a, b);
            }
            APP.with(|s| {
                if let Ok(mut slot) = s.try_borrow_mut() {
                    if let Some(app) = slot.as_mut() {
                        if m == WM_CONTEXTMENU {
                            app.pin_menu(b)
                        } else {
                            app.toggle_group(b, a)
                        }
                    }
                }
            });
            0
        }
        WM_TIMER if a == IDLE_WRITER_TIMER => {
            APP.with(|state| {
                if let Ok(mut state) = state.try_borrow_mut() {
                    if let Some(app) = state.as_mut() {
                        app.release_writers_when_idle();
                        app.render();
                    }
                }
            });
            0
        }
        WM_TIMER if a == WRITER_RETRY_TIMER => {
            APP.with(|state| {
                if let Ok(mut state) = state.try_borrow_mut() {
                    if let Some(app) = state.as_mut() {
                        app.retry_writer();
                        app.render();
                    }
                }
            });
            0
        }
        WM_TIMER if a == 67 => {
            APP.with(|state| {
                if let Ok(state) = state.try_borrow() {
                    if let Some(app) = state.as_ref() {
                        app.update_countdown();
                    }
                }
            });
            if !antigravity::requested() && theme::current().auto_usage {
                PostMessageW(w, REFRESH_LIMITS, 0, 0);
            }
            0
        }
        REFRESH_LIMITS => {
            APP.with(|s| {
                if let Ok(mut v) = s.try_borrow_mut() {
                    if let Some(app) = v.as_mut() {
                        app.refresh_limits();
                    }
                }
            });
            0
        }
        vanilla_tasks::OPEN => {
            let task_context = APP.with(|slot| {
                slot.try_borrow().ok().and_then(|state| {
                    state
                        .as_ref()
                        .map(|app| (app.selected.clone(), app.workspace.clone()))
                })
            });
            if let Some((chat, workspace)) = task_context {
                vanilla_tasks::manage(a as H, &chat, &workspace);
            }
            0
        }
        WM_SETTINGCHANGE | WM_THEMECHANGED | POPUP_PALETTE_CHANGED => {
            if m == POPUP_PALETTE_CHANGED || theme::refresh_system_theme() {
                APP.with(|slot| {
                    if let Ok(mut slot) = slot.try_borrow_mut() {
                        if let Some(app) = slot.as_mut() {
                            SendMessageW(
                                app.output,
                                WM_USER + 67,
                                0,
                                theme::color(appearance::CANVAS) as isize,
                            );
                            let dark: i32 = (!theme::is_light()) as i32;
                            windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute(
                                w,
                                20,
                                &dark as *const _ as _,
                                4,
                            );
                            app.dirty = true;
                            frame::refresh(w);
                            app.render();
                            RedrawWindow(
                                w,
                                std::ptr::null(),
                                0,
                                RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN,
                            );
                        }
                    }
                });
            }
            DefWindowProcW(w, m, a, b)
        }
        options::SHOW_ACCOUNT_ANALYTICS => {
            let pane = APP.with(|slot| {
                slot.try_borrow()
                    .ok()
                    .and_then(|state| state.as_ref()?.settings.as_ref().map(|(pane, ..)| *pane))
            });
            if let Some(pane) = pane {
                options::open_account_analytics(pane);
            }
            0
        }
        USAGE_LIMIT_NOTICE => {
            let preview = a != 0;
            let context = APP.with(|slot| {
                let slot = slot.try_borrow().ok()?;
                let app = slot.as_ref()?;
                if !preview && !app.usage_limit_notified {
                    return None;
                }
                let owner = app.settings.as_ref().map_or(w, |(pane, ..)| *pane);
                let reset = match app.weekly_meter {
                    _ if preview => Some(sample_usage_reset_time()),
                    (Some(0), reset) => reset,
                    _ => None,
                };
                Some((owner, reset))
            });
            if context.is_some_and(|(owner, reset)| usage_limit_popup(owner, reset, preview)) {
                PostMessageW(w, WM_COMMAND, OPTIONS, 0);
                PostMessageW(w, options::SHOW_USAGE, 0, 0);
            }
            0
        }
        options::SHOW_USAGE => {
            let pane = APP.with(|slot| {
                let slot = slot.try_borrow().ok()?;
                slot.as_ref()?.settings.as_ref().map(|(pane, ..)| *pane)
            });
            if let Some(pane) = pane {
                options::open_usage(pane);
            }
            0
        }
        account_setup::ACTION | account_setup::FINISHED | account_setup::AGY_CONNECTED => {
            APP.with(|slot| {
                if let Ok(mut slot) = slot.try_borrow_mut() {
                    if let Some(app) = slot.as_mut() {
                        match m {
                            account_setup::ACTION => app.start_account_setup(),
                            account_setup::FINISHED => app.finish_account_setup(a),
                            account_setup::AGY_CONNECTED if app.server.antigravity => app.reconnect_account(),
                            _ => {}
                        }
                    }
                }
            });
            0
        }
        options::ACCOUNT_MANAGE => {
            APP.with(|slot| {
                if let Ok(mut state) = slot.try_borrow_mut() {
                    if let Some(app) = state.as_mut() {
                        app.use_document_action(document::Action::OpenLink(
                            "https://chatgpt.com/#settings/Account".into(),
                        ));
                    }
                }
            });
            0
        }
        WM_TIMER if a == usage_web::CHECK_VIEW => {
            usage_web::check_loaded_view(w);
            0
        }
        usage_page::COMMAND => {
            APP.with(|state| {
                if let Ok(mut slot) = state.try_borrow_mut() {
                    if let Some(app) = slot.as_mut() {
                        app.usage_command(a, b);
                    }
                }
            });
            0
        }
        archive::OPEN => {
            APP.with(|state| {
                if let Ok(mut slot) = state.try_borrow_mut() {
                    if let Some(app) = slot.as_mut() {
                        app.fetch_archive(a as H, None);
                    }
                }
            });
            0
        }
        remote::COMMAND => {
            APP.with(|state| {
                if let Ok(mut slot) = state.try_borrow_mut() {
                    if let Some(app) = slot.as_mut() {
                        app.remote_command(a);
                    }
                }
            });
            0
        }
        WM_TIMER if a == remote::PAIR_TIMER => {
            APP.with(|state| {
                if let Ok(mut slot) = state.try_borrow_mut() {
                    if let Some(app) = slot.as_mut() {
                        app.check_remote_pairing();
                    }
                }
            });
            0
        }
        WM_COMMAND if (a & 65535) == OPTIONS => {
            APP.with(|state| {
                if let Some(app) = state.borrow_mut().as_mut() {
                    if let Some((pane, ..)) = &app.settings {
                        options::open_general(*pane);
                    } else {
                        let mut draft = Box::new(theme::current());
                        draft.startup = theme::launch_mode();
                        let pane = options::show(w, &app.account, &app.catalog, &mut draft);
                        if app.account_setup_busy {
                            options::setup_status(pane, true, "Account setup is in progress.");
                        }
                        if pane != 0 {
                            browser::show(false);
                            let previous_workspace = draft.workflow.workspace.clone();
                            app.settings =
                                Some((pane, draft, Choice::new_chat(), previous_workspace));
                            ShowWindow(app.output, SW_HIDE);
                            app.update_question_panel();
                            options::layout(w, pane);
                            app.update_remote_panel();
                        }
                    }
                }
            });
            0
        }
        updates::READY => {
            APP.with(|state| {
                if let Ok(state) = state.try_borrow() {
                    if let Some((pane, ..)) = state.as_ref().and_then(|app| app.settings.as_ref()) {
                        updates::render(*pane);
                    }
                }
            });
            0
        }
        options::APPLIED => {
            APP.with(|state| {
                if let Some(app) = state.borrow_mut().as_mut() {
                    if let Some((pane, draft, prior_choice, prior_workspace)) =
                        app.settings.as_mut()
                    {
                        let pane = *pane;
                        let workspace = draft.workflow.workspace.clone();
                        let adopt = app.selected.is_empty()
                            && !app.busy
                            && &app.workspace == prior_workspace;
                        *prior_workspace = workspace.clone();
                        let choice = Choice::new_chat();
                        let model_changed = choice != *prior_choice;
                        *prior_choice = choice.clone();
                        let size = draft.general.content_font as i32;
                        let face = draft.general.content_face.name();
                        notifications::sync_tray_icon(
                            w,
                            remote::host_window() && draft.client.close_to_tray,
                        );
                        if adopt {
                            app.set_folder(&workspace);
                        }
                        if model_changed {
                            app.new_choice = choice;
                            if app.selected.is_empty() {
                                app.choice = app.new_choice.clone();
                                app.sync_pickers();
                            }
                        }
                        SendMessageW(
                            app.output,
                            WM_USER + 67,
                            0,
                            theme::color(appearance::CANVAS) as isize,
                        );
                        let dark: i32 = (!frame::light()) as i32;
                        windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute(
                            app.w,
                            20,
                            &dark as *const _ as _,
                            4,
                        );
                        let font = app_font(face, size, 400);
                        if font != 0 {
                            SendMessageW(app.input, WM_SETFONT, font as usize, 1);
                            app.usage_tip.set_font(font);
                            app.context_tip.set_font(font);
                            app.question_panel.set_font(font);
                            DeleteObject(std::mem::replace(&mut app.input_font, font));
                        }
                        if app.refresh_ui_font() {
                            options::refresh_fonts(pane);
                        }
                        app.dirty = true;
                        frame::refresh(w);
                        app.render();
                        app.layout();
                        RedrawWindow(
                            pane,
                            std::ptr::null(),
                            0,
                            RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN,
                        );
                    }
                }
            });
            0
        }
        options::CLOSED => {
            APP.with(|state| {
                if let Some(app) = state.borrow_mut().as_mut() {
                    if let Some((pane, ..)) = app.settings.take() {
                        app.usage_page = None;
                        DestroyWindow(pane);
                        app.layout();
                        app.dirty = true;
                        app.render();
                        SetFocus(app.input);
                    }
                }
            });
            0
        }
        options::RESTART => {
            if updates::installing() {
                form::message(
                    w,
                    "Wait for the update to finish before restarting.",
                    "Update in progress",
                    MB_OK | MB_ICONINFORMATION,
                );
            } else {
                let result = APP.with(|slot| {
                    let mut slot = slot.borrow_mut();
                    let Some(app) = slot.as_mut() else {
                        return Ok(false);
                    };
                    if app.unfinished_work() {
                        return Err(
                            "Finish active turns or clear queued follow-ups before restarting."
                                .to_owned(),
                        );
                    }
                    app.save_resume()
                        .map_err(|error| format!("Could not save the chat session. {error}"))?;
                    app.restart_placement =
                        Some(window_placement::capture(w).unwrap_or(Value::Null));
                    Ok(true)
                });
                match result {
                    Ok(true) => {
                        window_placement::save(w);
                        DestroyWindow(w);
                    }
                    Ok(false) => {}
                    Err(message) => {
                        form::message(
                            w,
                            &message,
                            "Restart paused",
                            MB_OK | MB_ICONINFORMATION,
                        );
                    }
                }
            }
            0
        }
        WM_COMMAND if (a & 65535) == OUTPUT_ID && (a >> 16) as u32 == EN_VSCROLL => {
            if theme::has_background() {
                InvalidateRect(b, std::ptr::null(), 0);
            }
            0
        }
        images::PASTE if b != 0 => {
            APP.with(|slot| {
                if let Ok(mut slot) = slot.try_borrow_mut() {
                    if let Some(app) = slot.as_mut() {
                        match &*(b as *const std::io::Result<std::path::PathBuf>) {
                            Ok(path) if !app.busy || app.can_follow_up() => {
                                app.attach("Image".into(), json!({"type":"localImage","path":path}))
                            }
                            Ok(_) => app.info("Wait for the current task before adding an image."),
                            Err(error) => app.info(&error.to_string()),
                        }
                        app.render();
                    }
                }
            });
            0
        }
        WM_PAINT => {
            appearance::paint(w);
            0
        }
        WM_LBUTTONDOWN => {
            let transcript = APP.with(|state| {
                state.try_borrow().ok().and_then(|state| {
                    state
                        .as_ref()
                        .filter(|app| app.settings.is_none())
                        .map(|app| {
                            if IsWindowVisible(app.output) != 0 {
                                app.output
                            } else {
                                w
                            }
                        })
                })
            });
            if let Some(transcript) = transcript {
                SetFocus(transcript);
            }
            DefWindowProcW(w, m, a, b)
        }
        WM_ERASEBKGND => 1,
        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
            appearance::control_color(a as isize, b)
        }
        WM_MEASUREITEM => {
            if chatmenu::measure(w, b) {
                1
            } else {
                appearance::measure(b)
            }
        }
        WM_DRAWITEM => {
            if chatmenu::draw(b) {
                1
            } else if matches!((*(b as *const DRAWITEMSTRUCT)).CtlID as usize, question_panel::REOPEN | browser::FIRST..=browser::LAST) {
                appearance::settings_button(
                    &*(b as *const DRAWITEMSTRUCT),
                    None,
                    appearance::SettingsButton::Action,
                );
                1
            } else {
                appearance::draw(b)
            }
        }
        SERVER_READY => {
            // Drain batches during streaming, with no periodic work while idle.
            APP.with(|v| {
                if let Ok(mut slot) = v.try_borrow_mut() {
                    if let Some(app) = slot.as_mut() {
                        if !app.wake_pending {
                            app.wake_pending = SetTimer(w, SERVER_DRAIN_TIMER, 30, None) != 0;
                            if !app.wake_pending {
                                app.tick();
                            }
                        }
                    }
                } else {
                    SetTimer(w, SERVER_DRAIN_TIMER, 30, None);
                }
            });
            0
        }
        WM_GETMINMAXINFO => {
            let limits = &mut *(b as *mut MINMAXINFO);
            limits.ptMinTrackSize.x = 790;
            limits.ptMinTrackSize.y = 555;
            0
        }
        WM_TIMER if a == notifications::EXPIRY_TIMER => {
            notifications::expire(w);
            0
        }
        WM_SIZE | WM_TIMER | WM_COMMAND => {
            APP.with(|v| {
                if let Ok(mut slot) = v.try_borrow_mut() {
                    if let Some(app) = slot.as_mut() {
                        match m {
                            WM_SIZE if a != SIZE_MINIMIZED as usize => app.resize(),
                            WM_TIMER if a == SERVER_DRAIN_TIMER => {
                                KillTimer(w, SERVER_DRAIN_TIMER);
                                app.wake_pending = false;
                                app.tick();
                            }
                            WM_COMMAND => app.action(a & 65535, (a >> 16) as u32),
                            _ => {}
                        }
                    }
                }
            });
            0
        }
        WM_CLOSE | notifications::QUIT => {
            let interactive = APP.with(|slot| {
                slot.try_borrow().ok().is_some_and(|state| {
                    state
                        .as_ref()
                        .is_some_and(|app| !app.extra.scheduled_window)
                })
            });
            if m == WM_CLOSE
                && !antigravity::requested()
                && remote::host_window()
                && theme::client(|settings| settings.close_to_tray)
            {
                if interactive {
                    window_placement::save(w);
                }
                notifications::hide_to_tray(w);
            } else {
                let busy = APP.with(|state| {
                    state
                        .try_borrow()
                        .ok()
                        .and_then(|slot| slot.as_ref().map(App::unfinished_work))
                        .unwrap_or(true)
                });
                if !busy || form::message(
                    w,
                    "Quit Codex Lite? This can interrupt chats and discard queued follow-ups.",
                    "Codex Lite",
                    MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
                ) == IDYES {
                    let saved = APP.with(|state| {
                        state.borrow_mut().as_mut().map_or(Ok(()), App::save_resume)
                    });
                    if let Err(error) = saved {
                        form::message(
                            w, &format!("Could not save your draft. {error}"),
                            "Quit paused", MB_OK | MB_ICONWARNING,
                        );
                        return 0;
                    }
                    if interactive && IsWindowVisible(w) != 0 { window_placement::save(w); }
                    DestroyWindow(w);
                }
            }
            0
        }
        question_panel::COMMAND => {
            APP.with(|slot| {
                if let Ok(mut slot) = slot.try_borrow_mut() {
                    if let Some(app) = slot.as_mut() {
                        app.question_command(a, b);
                    }
                }
            });
            0
        }
        notifications::TRAY_MESSAGE => {
            notifications::tray_event(w, b as u32);
            0
        }
        m if m >= 0xc000 && m == notifications::taskbar_created() => {
            notifications::restore_tray_icon(w);
            0
        }
        notifications::MESSAGE => {
            notifications::event(w, a as u32, b as u32);
            0
        }
        WM_DESTROY => {
            browser::close();
            SetThreadExecutionState(ES_CONTINUOUS);
            notifications::clear(w);
            notifications::clear_tray(w);
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(w, m, a, b),
    }
}
fn main() {
    unsafe {
        // Match the installed shortcut's taskbar identity across launches and updates.
        windows_sys::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(
            windows_sys::w!("NiceLikeTryce.CodexLite"),
        );
        if let Err(error) = paths::initialize() {
            form::message(
                0,
                &format!("Could not open Codex Lite folders. {error}"),
                "Cannot start Codex Lite",
                MB_OK | MB_ICONERROR,
            );
            return;
        }
        SetProcessDPIAware();
        let preview = std::env::args().any(|arg| arg == "--preview-usage-warning");
        if preview && !usage_limit_popup(0, Some(sample_usage_reset_time()), true) {
            return;
        }
        let minimized = std::env::args().any(|arg| arg == "--minimized");
        let analytics = preview || std::env::args().any(|arg| arg == "--account-analytics");
        let agy = antigravity::requested();
        if agy && !theme::client(|settings| settings.antigravity) {
            form::message(0, "Enable Antigravity in Settings → Connections.", "Antigravity", MB_OK);
            return;
        }
        let primary = if !agy && remote::host_window() {
            match instance::enter(minimized, analytics) {
                Ok(Some(primary)) => Some(primary),
                Ok(None) => return,
                Err(error) => {
                    form::message(
                        0,
                        &format!(
                            "Could not open the Codex Lite instance lock. {error}"
                        ),
                        "Cannot start Codex Lite",
                        MB_OK | MB_ICONERROR,
                    );
                    return;
                }
            }
        } else {
            None
        };
        let instance = GetModuleHandleW(std::ptr::null());
        let class = wide("CodexLiteWindow");
        let mut wc: WNDCLASSW = zeroed();
        wc.style = CS_HREDRAW | CS_VREDRAW;
        wc.lpfnWndProc = Some(proc);
        wc.hInstance = instance;
        wc.lpszClassName = class.as_ptr();
        wc.hCursor = LoadCursorW(0, IDC_ARROW);
        wc.hIcon = app_icon();
        wc.hbrBackground = (COLOR_BTNFACE + 1) as isize;
        RegisterClassW(&wc);
        let w = CreateWindowExW(
            0,
            class.as_ptr(),
            wide(if agy { "Codex Lite · Antigravity" } else { "Codex Lite" }).as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            1000,
            700,
            0,
            0,
            instance,
            std::ptr::null(),
        );
        if w == 0 {
            return;
        }
        if let Some(primary) = &primary {
            primary.publish(w);
        }
        // DWMWA_USE_IMMERSIVE_DARK_MODE only affects this application window.
        let dark: i32 = (!theme::is_light()) as i32;
        windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute(w, 20, &dark as *const _ as _, 4);
        let dpi = windows_sys::Win32::UI::HiDpi::GetDpiForWindow(w).max(96);
        for (kind, metric) in [(ICON_BIG, SM_CXICON), (ICON_SMALL, SM_CXSMICON)] {
            let size = windows_sys::Win32::UI::HiDpi::GetSystemMetricsForDpi(metric, dpi);
            SendMessageW(w, WM_SETICON, kind as usize, app_icon_at(size));
        }
        frame::refresh(w);
        let server = match Server::launch(w) {
            Ok(v) => v,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound
                && !std::env::args_os().any(|arg| arg == "--scheduled") =>
            {
                Server::offline(agy)
            }
            Err(e) => {
                form::message(
                    0,
                    &e.to_string(),
                    "Cannot start Codex",
                    MB_OK | MB_ICONERROR,
                );
                return;
            }
        };
        let mut app = App::new(w, server);
        app.open_thread = std::env::args()
            .skip_while(|x| x != "--thread")
            .nth(1)
            .filter(|id| {
                !id.is_empty()
                    && id.len() < 100
                    && id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            });
        if let Some(id) = std::env::args().skip_while(|s| s != "--scheduled").nth(1) {
            let Ok(data) = schedule::request(&id, "get", Value::Null) else {
                return;
            };
            if data["status"] != "Active" || strv(&data, "prompt").trim().is_empty() {
                return;
            }
            app.open_thread = if data.get("threadId").is_some() {
                data["threadId"]
                    .as_str()
                    .filter(|id| schedule::valid_id(id))
                    .map(str::to_owned)
            } else {
                Some(id.clone())
            };
            if !strv(&data, "workspace").is_empty() {
                app.set_folder(strv(&data, "workspace"));
            }
            app.initial_list = false;
            app.schedule_id = Some(id);
            app.run_schedule = Some(strv(&data, "prompt").to_owned());
            app.extra.scheduled_window = true;
        } else if let Ok(dir) = paths::data_dir() {
            let last_chat = if agy { "agy-last-chat.json" } else { "last-chat.json" };
            let resume = if agy { "agy-chat-resume.json" } else { "chat-resume.json" };
            app.last_chat = Some(paths::LastChat::load(dir.join(last_chat)));
            app.load_resume(dir.join(resume));
            if agy && std::env::args().any(|arg| arg == "--new-chat") {
                app.initial_list = false;
                if let Some(workspace) = std::env::args().skip_while(|arg| arg != "--workspace").nth(1) {
                    if std::path::Path::new(&workspace).is_absolute() && std::path::Path::new(&workspace).is_dir() {
                        app.set_folder(&workspace);
                    }
                }
            }
        }
        app.layout();
        app.render();
        notifications::sync_tray_icon(
            w,
            primary.is_some() && theme::client(|settings| settings.close_to_tray),
        );
        let interactive = !app.extra.scheduled_window;
        APP.with(|a| *a.borrow_mut() = Some(app));
        SetTimer(w, 67, 300000, None);
        let restart_placement = std::env::args()
            .skip_while(|arg| arg != "--restart-placement")
            .nth(1)
            .and_then(|value| serde_json::from_str::<Value>(&value).ok());
        window_placement::show_on_launch(
            w,
            window_placement::restore(w, minimized, restart_placement.as_ref()),
            interactive && !minimized,
        );
        if analytics {
            PostMessageW(w, WM_COMMAND, OPTIONS, 0);
            PostMessageW(w, options::SHOW_ACCOUNT_ANALYTICS, 0, 0);
        }
        let mut m: MSG = zeroed();
        CLICK_OWNER.set(w);
        // Observe the same mouse messages inside native dialog and menu loops.
        let click_hook = SetWindowsHookExW(WH_GETMESSAGE, Some(observe_click), 0, GetWindowThreadProcessId(w, std::ptr::null_mut()));
        while GetMessageW(&mut m, 0, 0, 0) > 0 {
            if click_hook == 0 {
                acknowledge_app_click(w, &m);
            }
            if APP.with(|slot| {
                slot.borrow()
                    .as_ref()
                    .is_some_and(|app| app.question_panel.keyboard(&m))
            }) {
                continue;
            }
            if m.message == WM_KEYDOWN
                && m.wParam == 0x41
                && GetKeyState(VK_CONTROL as i32) < 0
                && GetKeyState(VK_MENU as i32) >= 0
                && GetKeyState(VK_SHIFT as i32) >= 0
            {
                let focus = GetFocus();
                let editable = APP.with(|state| {
                    state
                        .borrow()
                        .as_ref()
                        .filter(|app| {
                            app.settings.is_none() && GetAncestor(m.hwnd, GA_ROOT) == app.w
                        })
                        .map(|app| {
                            if shortcuts::is_text_control(focus) {
                                focus
                            } else if IsWindowVisible(app.output) != 0 {
                                app.output
                            } else {
                                app.input
                            }
                        })
                });
                if let Some(editable) = editable {
                    if editable != focus {
                        SetFocus(editable);
                    }
                    SendMessageW(editable, EM_SETSEL, 0, -1);
                    continue;
                }
            }
            if m.message == WM_MBUTTONDOWN && (m.hwnd == w || IsChild(w, m.hwnd) != 0) {
                let mut point = POINT {
                    x: m.lParam as i16 as i32,
                    y: (m.lParam >> 16) as i16 as i32,
                };
                if ClientToScreen(m.hwnd, &mut point) != 0 {
                    let edit = APP.with(|slot| {
                        slot.borrow()
                            .as_ref()
                            .and_then(|app| app.middle_scroll_target(point))
                    });
                    if edit.is_some_and(|edit| surface::begin_autoscroll(edit, point)) {
                        continue;
                    }
                }
            }
            if m.message == WM_MOUSEWHEEL {
                let point = POINT {
                    x: m.lParam as i16 as i32,
                    y: (m.lParam >> 16) as i16 as i32,
                };
                let target = APP.with(|state| {
                    state
                        .borrow()
                        .as_ref()
                        .and_then(|app| app.wheel_target(m.hwnd, point))
                });
                if let Some(target) = target {
                    SendMessageW(target, m.message, m.wParam, m.lParam);
                    continue;
                }
            }
            if m.message == WM_KEYDOWN
                && m.wParam == VK_ESCAPE as usize
                && (m.hwnd == w || IsChild(w, m.hwnd) != 0)
            {
                match GetDlgCtrlID(m.hwnd) as usize {
                    TITLE_EDIT => APP.with(|s| {
                        if let Some(a) = s.borrow_mut().as_mut() {
                            a.finish_title(false);
                            SetFocus(a.input);
                        }
                    }),
                    SIDEBAR_SEARCH => set(m.hwnd, ""),
                    _ => {
                        if APP.with(|slot| {
                            slot.borrow()
                                .as_ref()
                                .is_some_and(|app| app.settings.is_some())
                        }) {
                            PostMessageW(w, options::CLOSED, 0, 0);
                        }
                    }
                }
                continue;
            }
            if m.message == WM_KEYDOWN
                && m.wParam == VK_RETURN as usize
                && GetDlgCtrlID(m.hwnd) as usize == TITLE_EDIT
            {
                APP.with(|s| {
                    if let Some(a) = s.borrow_mut().as_mut() {
                        a.finish_title(true);
                        SetFocus(a.input);
                    }
                });
                continue;
            }
            if m.message == WM_KEYDOWN
                && m.wParam == VK_RETURN as usize
                && GetDlgCtrlID(m.hwnd) as usize == SIDEBAR_SEARCH
            {
                APP.with(|slot| {
                    if let Some(app) = slot.borrow_mut().as_mut() {
                        if !app.starting_turn() && !text(app.search).trim().is_empty() {
                            app.open_sidebar_hit(order::item(app.list, 0));
                            app.render();
                        }
                    }
                });
                continue;
            }
            if matches!(m.message, WM_KEYDOWN | WM_SYSKEYDOWN)
                && (m.hwnd == w || IsChild(w, m.hwnd) != 0)
                && APP.with(|slot| {
                    slot.borrow()
                        .as_ref()
                        .is_some_and(|app| app.settings.is_none())
                })
            {
                if let Some(command) = theme::client(|settings| settings.shortcuts.command(&m)) {
                    if command == SIDEBAR_SEARCH {
                        APP.with(|slot| {
                            if let Some(app) = slot.borrow_mut().as_mut() {
                                if appearance::sidebar_collapsed(w) {
                                    app.action(SIDEBAR_TOGGLE, 0);
                                    ShowWindow(app.search, SW_SHOWNA);
                                }
                            }
                        });
                        let search = GetDlgItem(w, SIDEBAR_SEARCH as i32);
                        SetFocus(search);
                        SendMessageW(search, EM_SETSEL, 0, -1);
                    } else {
                        PostMessageW(w, WM_COMMAND, command, 0);
                    }
                    continue;
                }
            }
            if m.message == WM_KEYDOWN
                && m.wParam == VK_RETURN as usize
                && GetKeyState(VK_SHIFT as i32) >= 0
                && GetKeyState(VK_MENU as i32) >= 0
                && APP.with(|s| {
                    s.borrow()
                        .as_ref()
                        .is_some_and(|a| a.input == GetFocus() && a.settings.is_none())
                })
            {
                PostMessageW(w, WM_COMMAND, SEND, 0);
                continue;
            }
            let page = APP.with(|slot| {
                slot.borrow()
                    .as_ref()
                    .and_then(|app| app.settings.as_ref().map(|(pane, ..)| *pane))
            });
            if IsDialogMessageW(page.unwrap_or(w), &m) == 0 {
                TranslateMessage(&m);
                DispatchMessageW(&m);
            }
        }
        if click_hook != 0 {
            UnhookWindowsHookEx(click_hook);
        }
        CLICK_OWNER.set(0);
        let restart = APP.with(|s| {
            if let Some(a) = s.borrow_mut().take() {
                // Release this process's relay before relaunching, keeping the saved pairing.
                if a.remote.holds_connection() {
                    a.server.release_remote_for_exit();
                }
                DeleteObject(a.title_font);
                DeleteObject(a.font);
                DeleteObject(a.input_font);
                a.restart_placement
            } else {
                None
            }
        });
        drop(primary);
        if let Some(placement) = restart {
            if let Err(error) = std::env::current_exe().and_then(|exe| {
                std::process::Command::new(exe)
                    .arg("--restart-placement")
                    .arg(placement.to_string())
                    .spawn()
            }) {
                form::message(
                    0,
                    &format!(
                        "Open Codex Lite again to finish restarting. {error}"
                    ),
                    "Could not restart Codex Lite",
                    MB_OK | MB_ICONERROR,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_cli_does_not_block_account_setup() {
        unsafe {
            let window = make_resume_test_window();
            let app = App::new(window, Server::offline(false));
            assert!(!app.online);
            assert!(app.pending.is_empty());
            assert!(text(app.status).contains("Account"));
            drop(app);
            DestroyWindow(window);
        }
    }

    unsafe fn make_resume_test_window() -> H {
        CreateWindowExW(
            0,
            wide("STATIC").as_ptr(),
            std::ptr::null(),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            0,
            0,
            1000,
            700,
            0,
            0,
            GetModuleHandleW(std::ptr::null()),
            std::ptr::null(),
        )
    }

    #[test]
    fn follow_up_feedback_follows_working_and_expires_independently() {
        unsafe {
            let window = make_resume_test_window();
            let mut app = App::new(window, Server::launch(0).unwrap());
            theme::test_palette(theme::Settings::default());
            app.busy = true;
            app.show_running_status();
            app.show_steer_feedback(FOLLOW_UP_SENT);
            for _ in 0..4 {
                let status = text(app.status);
                assert!(status.starts_with("Working"));
                assert!(status.ends_with("\tFollow-up sent to the current turn"));
                app.advance_progress();
            }
            app.event(json!({"method":"turn/completed","params":{"threadId":app.selected,
                "turn":{"id":"short-turn","status":"interrupted"}}}));
            assert!(text(app.status).ends_with(FOLLOW_UP_SENT));
            app.busy = true;
            app.show_running_status();
            APP.with(|slot| *slot.borrow_mut() = Some(app));
            proc(window, WM_TIMER, STEER_STATUS_TIMER, 0);
            let app = APP.with(|slot| slot.borrow_mut().take().unwrap());
            assert!(text(app.status).starts_with("Working"));
            assert!(!text(app.status).contains("Follow-up sent"));
            let mut app = app;
            app.selected = "reasoning-test".into();
            app.live_turn = "t".into();
            app.event(json!({"method":"item/started","params":{"threadId":"reasoning-test","item":{"type":"reasoning","id":"r"}}}));
            assert!(text(app.status).starts_with("Thinking"));
            app.event(json!({"method":"item/started","params":{"threadId":"reasoning-test","item":{"type":"commandExecution","id":"w"}}}));
            assert!(text(app.status).starts_with("Working"));
            app.event(json!({"method":"item/completed","params":{"threadId":"reasoning-test","item":{"type":"commandExecution","id":"w"}}}));
            assert!(text(app.status).starts_with("Thinking"));
            app.event(json!({"method":"item/completed","params":{"threadId":"reasoning-test","item":{"type":"reasoning","id":"r"}}}));
            assert!(text(app.status).starts_with("Working"));
            DestroyWindow(window);
        }
    }

    #[test]
    fn dark_sidebar_draws_gray_headings_and_colored_chat_activity() {
        unsafe {
            let window = make_resume_test_window();
            let mut app = App::new(window, Server::launch(0).unwrap());
            theme::test_palette(theme::Settings::default());
            app.rows = vec![
                ("active".into(), "Active chat".into()),
                ("done".into(), "Finished chat".into()),
                ("idle".into(), "● Title with a dot".into()),
            ];
            app.groups = order::Groups::default();
            app.groups.closed = [false, false];
            app.groups.pins.push("active".into());
            app.selected = "active".into();
            app.busy = true;
            app.completed_chats.insert("done".into());
            app.rebuild_list();
            let screen = GetDC(window);
            let memory = CreateCompatibleDC(screen);
            let bitmap = CreateCompatibleBitmap(screen, 240, 39);
            let previous = SelectObject(memory, bitmap);
            let render = |row, activity| {
                let index = (0..SendMessageW(app.list, LB_GETCOUNT, 0, 0))
                    .find(|&i| order::item(app.list, i) == row)
                    .unwrap();
                assert_eq!(order::row_data(app.list, index), (row, activity));
                let draw = DRAWITEMSTRUCT {
                    CtlType: ODT_LISTBOX, CtlID: LIST as u32, itemID: index as u32,
                    hwndItem: app.list, hDC: memory,
                    rcItem: RECT { left: 0, top: 0, right: 240, bottom: 39 },
                    ..zeroed()
                };
                assert_eq!(appearance::draw((&draw as *const DRAWITEMSTRUCT) as isize), 1);
                GetPixel(memory, 33 + popup::px(app.list, 9) / 2, 19)
            };
            let green = 69 | 179 << 8 | 104 << 16;
            let blue = 79 | 148 << 8 | 242 << 16;
            assert_eq!(render(0, order::Activity::Working), green);
            assert_eq!(render(1, order::Activity::Complete), blue);
            assert!(![green, blue].contains(&render(2, order::Activity::Idle)));
            for group in [order::PINNED, order::OTHER] {
                render(group, order::Activity::Idle);
                assert_eq!(GetTextColor(memory), 0x858585);
            }
            SelectObject(memory, previous);
            DeleteObject(bitmap);
            DeleteDC(memory);
            ReleaseDC(window, screen);
            DestroyWindow(window);
        }
    }

    #[test]
    fn model_picker_stays_stable_until_selected_chat_metadata_arrives() {
        unsafe {
            let w = CreateWindowExW(
                0, wide("STATIC").as_ptr(), std::ptr::null(), WS_OVERLAPPED,
                0, 0, 900, 700, 0, 0, GetModuleHandleW(std::ptr::null()), std::ptr::null(),
            );
            let mut app = App::new(w, Server::launch(0).unwrap());
            app.online = true;
            app.catalog = vec![
                Model::parse(&json!({"model":"a","displayName":"Alpha","isDefault":true})).unwrap(),
                Model::parse(&json!({"model":"b","displayName":"Beta"})).unwrap(),
            ];
            app.selected = "picker-test-source".into();
            app.choice = Choice::default();
            app.defaults = Choice::default();
            app.inherited = Choice { model: "b".into(), effort: String::new() };
            app.sync_pickers();
            let picker = app.btn(MODEL);
            let original = text(picker);
            assert_eq!(original, "Beta");
            let screen = GetDC(0);
            let canvas = CreateCompatibleDC(screen);
            let bitmap = CreateCompatibleBitmap(screen, 120, 30);
            let previous = SelectObject(canvas, bitmap);
            PatBlt(canvas, 0, 0, 120, 30, WHITENESS);
            SendMessageW(picker, WM_ERASEBKGND, canvas as usize, 0);
            assert_eq!(GetPixel(canvas, 2, 2), 0x00ff_ffff);
            SelectObject(canvas, previous);
            DeleteObject(bitmap);
            DeleteDC(canvas);
            ReleaseDC(0, screen);
            app.select("picker-test-target".into());
            app.sync_pickers();
            app.controls();
            assert_eq!(text(picker), original);
            assert_eq!(GetWindowLongPtrW(picker, GWL_STYLE) & WS_DISABLED as isize, 0);
            assert!(!app.can_edit_turn_options());
            let read = app.pending.iter().find_map(|(id, pending)| {
                matches!(pending, Pending::Read(chat, _, false) if chat == "picker-test-target")
                    .then_some(*id)
            }).unwrap();
            app.response(read, &json!({"result":{"thread":{"id":"picker-test-target","model":"a"}}}));
            assert_eq!(text(picker), "Alpha");
            DestroyWindow(w);
        }
    }

    #[test]
    fn send_and_stop_repaint_one_visible_composer_button() {
        unsafe extern "system" fn count_visibility(
            window: H, message: u32, w: usize, l: isize, _: usize, count: usize,
        ) -> isize {
            if message == WM_SHOWWINDOW {
                *(count as *mut usize) += 1;
            }
            windows_sys::Win32::UI::Shell::DefSubclassProc(window, message, w, l)
        }
        unsafe {
            let window = make_resume_test_window();
            let mut app = App::new(window, Server::launch(0).unwrap());
            app.online = true;
            app.resumed = true;
            app.selected = "turn-action-test".into();
            app.layout();
            ShowWindow(window, SW_SHOWNOACTIVATE);
            set(app.input, "Test prompt.");
            app.render();
            let button = app.btn(TURN_ACTION);
            let mut visibility = 0usize;
            windows_sys::Win32::UI::Shell::SetWindowSubclass(
                button, Some(count_visibility), 1, &mut visibility as *mut _ as usize,
            );
            let mut initial: RECT = zeroed();
            GetWindowRect(button, &mut initial);
            assert_ne!(IsWindowVisible(button), 0);
            assert_eq!(text(button), "Send");
            app.action(TURN_ACTION, 0);
            assert!(matches!(app.pending.get(&app.seq), Some(Pending::Send)));
            assert_eq!(text(button), "Stop");
            app.response(app.seq, &json!({"result":{"turn":{"id":"live"}}}));
            app.render();
            let dc = GetDC(button);
            let erased = SendMessageW(button, WM_ERASEBKGND, dc as usize, 0);
            ReleaseDC(button, dc);
            assert_eq!(erased, 1);
            let screen = GetDC(window);
            let frame = CreateCompatibleDC(screen);
            let image = CreateCompatibleBitmap(screen, 34, 34);
            let previous = SelectObject(frame, image);
            SendMessageW(button, BM_SETSTATE, 1, 0);
            SendMessageW(button, WM_PRINTCLIENT, frame as usize, PRF_CLIENT as isize);
            let background = theme::color(appearance::COMPOSER);
            assert_eq!(GetPixel(frame, 2, 2), background);
            assert_ne!(GetPixel(frame, 17, 4), background);
            SendMessageW(button, BM_SETSTATE, 0, 0);
            app.action(TURN_ACTION, 0);
            assert!(matches!(app.pending.get(&app.seq), Some(Pending::Stop(_))));
            app.event(json!({"method":"turn/completed","params":{
                "threadId":"turn-action-test","turn":{"id":"live","status":"interrupted"}
            }}));
            app.render();
            assert_eq!(text(app.status), "Interrupted");
            let mut final_bounds: RECT = zeroed();
            GetWindowRect(button, &mut final_bounds);
            assert_ne!(IsWindowVisible(button), 0);
            assert_ne!(EqualRect(&initial, &final_bounds), 0);
            assert_eq!(text(button), "Send");
            assert_eq!(visibility, 0);
            SendMessageW(button, WM_PRINTCLIENT, frame as usize, PRF_CLIENT as isize);
            assert_eq!(GetPixel(frame, 2, 2), background);
            assert_ne!(GetPixel(frame, 17, 4), background);
            SelectObject(frame, previous);
            DeleteObject(image);
            DeleteDC(frame);
            ReleaseDC(window, screen);
            DestroyWindow(window);
        }
    }

    #[test]
    fn send_shows_progress_before_resume_and_preserves_loaded_history() {
        unsafe {
            let window = make_resume_test_window();
            let mut app = App::new(window, Server::launch(0).unwrap());
            app.online = true;
            app.selected = "send-test-chat".into();
            app.history
                .update("earlier", "Codex", "Keep the loaded reply.", false);
            set(app.input, "Check the next item.");

            app.send();
            assert!(app.busy);
            assert!(text(app.status).starts_with("Sending"));
            assert_eq!(text(app.input), "Check the next item.");
            let resume = app.seq;
            assert!(matches!(app.pending.get(&resume), Some(Pending::Resume)));
            app.response(
                resume,
                &json!({"result":{"thread":{
                    "id":"send-test-chat","status":{"type":"active"},"turns":[]
                }}}),
            );
            assert!(!app.busy);
            assert_eq!(text(app.input), "Check the next item.");
            assert!(!app.pending.values().any(|p| matches!(p, Pending::Send)));

            app.send();
            app.response(
                app.seq,
                &json!({"result":{"thread":{
                    "id":"send-test-chat","status":{"type":"idle"},"turns":[]
                }}}),
            );
            assert!(matches!(app.pending.get(&app.seq), Some(Pending::Send)));
            assert_eq!(app.history.messages[0].2, "Keep the loaded reply.");
            DestroyWindow(window);
        }
    }

    #[test]
    fn closing_chat_reports_short_status_and_retries_the_draft() {
        unsafe {
            let window = make_resume_test_window();
            let mut app = App::new(window, Server::launch(0).unwrap());
            app.online = true;
            app.selected = "closing-chat-test".into();
            let draft = "Keep this message.";
            set(app.input, draft);
            app.send();
            app.response(app.seq, &json!({"error":{"message":
                "thread closing-chat-test is closing; retry thread/resume after the thread closes"
            }}));
            assert_eq!(text(app.status), "Chat closing");
            assert_eq!(text(app.input), draft);
            assert!(app.writer_retry.is_some());
            assert!(!app.busy);

            app.retry_writer();
            assert!(matches!(app.pending.get(&app.seq), Some(Pending::Resume)));
            app.response(app.seq, &json!({"result":{"thread":{
                "id":"closing-chat-test","status":{"type":"idle"}
            }}}));
            assert!(matches!(app.pending.get(&app.seq), Some(Pending::Send)));
            app.response(app.seq, &json!({"result":{"turn":{"id":"test-turn"}}}));
            assert!(app.writer_retry.is_none());
            assert!(text(app.input).is_empty());

            app.event(json!({"method":"error","params":{
                "threadId":"closing-chat-test","error":{"message":"Server diagnostic with internal details."}
            }}));
            assert_eq!(text(app.status), "Turn failed");
            DestroyWindow(window);
        }
    }

    #[test]
    fn usage_reset_updates_footer_before_refresh_and_ignores_old_reads() {
        unsafe {
            let window = make_resume_test_window();
            let mut app = App::new(window, Server::launch(0).unwrap());
            app.weekly_meter = (Some(0), Some(1_800_000_000));
            app.pending.insert(501, Pending::Limits);
            app.pending.insert(502, Pending::Usage(window, usage_page::Request::Limits));
            app.reset_usage_meter();
            assert!(text(app.usage).starts_with("100%"));
            assert!(!app.pending.contains_key(&501) && !app.pending.contains_key(&502));
            app.show_limits(&Value::Null);
            assert!(text(app.usage).starts_with("100%"));
            app.show_limits(&json!({"rateLimits":{"primary":{"windowDurationMins":10080,"usedPercent":3}}}));
            assert!(text(app.usage).starts_with("97%"));
            DestroyWindow(window);
        }
    }

    #[test]
    fn antigravity_footer_links_out_without_requesting_limits() {
        unsafe {
            let window = make_resume_test_window();
            let mut app = App::new(window, Server::offline(true));
            app.online = true;
            app.refresh_limits();
            app.show_limits(&json!({"rateLimits":{"primary":{"windowDurationMins":10080,"usedPercent":3}}}));
            assert_eq!(text(app.usage), "Google usage links");
            assert!(!app.pending.values().any(|p| matches!(p, Pending::Limits)));
            DestroyWindow(window);
        }
    }

    #[test]
    fn restart_recovers_unsent_drafts_and_the_matching_reading_position() {
        unsafe {
            let file = paths::data_dir().unwrap().join(format!(
                "resume-test-{:?}.json",
                windows::Win32::System::Com::CoCreateGuid().unwrap()
            ));
            let sample = (0..150)
                .map(|index| format!("Transcript line {index}\n"))
                .collect::<String>();
            let first = make_resume_test_window();
            let mut app = App::new(first, Server::launch(0).unwrap());
            std::fs::write(&file, r#""invalid saved session""#).unwrap();
            app.load_resume(file.clone());
            assert!(app.drafts.is_empty() && app.resume_bookmark.is_none());
            app.selected = "resume-test".into();
            app.layout();
            ShowWindow(first, SW_SHOWNOACTIVATE);
            app.history.update("same-message", "Codex", &sample, false);
            app.render();
            SendMessageW(app.output, EM_LINESCROLL, 0, -45);
            let before = SendMessageW(app.output, EM_GETFIRSTVISIBLELINE, 0, 0);
            assert!(before > 0);
            set(app.input, "Unsent draft");
            app.extra.draft.items.push((
                "notes.txt".into(),
                json!({"type":"text","text":"Attached local path: notes.txt"}),
            ));
            app.drafts
                .insert("another-chat".into(), "Other draft".into());
            app.save_resume().unwrap();
            assert!(!app.unfinished_work());
            app.busy = true;
            assert!(app.unfinished_work());
            DestroyWindow(first);
            drop(app);

            let second = make_resume_test_window();
            let mut reopened = App::new(second, Server::launch(0).unwrap());
            reopened.load_resume(file.clone());
            reopened.layout();
            ShowWindow(second, SW_SHOWNOACTIVATE);
            reopened.select("resume-test".into());
            assert_eq!(text(reopened.input), "Unsent draft");
            assert_eq!(reopened.drafts["another-chat"], "Other draft");
            assert_eq!(reopened.extra.draft.items[0].0, "notes.txt");
            assert!(!reopened.unfinished_work());
            reopened
                .history
                .update("same-message", "Codex", &sample, false);
            reopened.finish_history_part();
            reopened.render();
            reopened.finish_history_part();
            assert!(reopened.dirty);
            reopened.render();
            assert_eq!(
                SendMessageW(reopened.output, EM_GETFIRSTVISIBLELINE, 0, 0),
                before
            );
            assert!(reopened.resume_bookmark.is_none());
            DestroyWindow(second);
            std::fs::remove_file(file).unwrap();
        }
    }

    #[test]
    fn async_questions_open_a_pending_panel_and_keep_clean_answers() {
        unsafe {
            let window = make_resume_test_window();
            let mut app = App::new(window, Server::launch(0).unwrap());
            app.layout();
            app.selected = "chat-fixture".into();
            app.history.item(
                &json!({"type":"agentMessage","id":"call_fixture","delivery":"async","text":"",
                "questions":[{"title":"Choose one","options":["First","Second"]}]}),
            );
            app.render();
            assert!(app.question_panel.visible());
            assert!(app.transcript_actions.iter().any(|action| matches!(action, document::Action::OpenQuestion(item) if item == "call_fixture")));
            let choices = HashMap::from([(
                questions::answer_key("call_fixture", 0),
                "Second".to_owned(),
            )]);
            let envelope = questions::encode_replies(
                "call_fixture",
                &app.history.async_questions["call_fixture"],
                &choices,
                &app.history.question_answers,
            )
            .unwrap();
            app.history.item(&json!({"type":"userMessage","id":"reply","content":[{"type":"text","text":envelope}]}));
            app.dirty = true;
            app.render();
            assert_eq!(app.history.messages.last().unwrap().2, "Second");
            assert!(!text(app.output).contains("send_user_message_question_reply"));
            assert!(!app.question_panel.visible());
            DestroyWindow(window);
        }
    }

    #[test]
    fn launch_restores_the_last_chat_even_when_it_is_on_a_later_page() {
        unsafe {
            let create_window = || {
                CreateWindowExW(
                    0,
                    wide("STATIC").as_ptr(),
                    std::ptr::null(),
                    WS_OVERLAPPEDWINDOW,
                    0,
                    0,
                    1000,
                    700,
                    0,
                    0,
                    GetModuleHandleW(std::ptr::null()),
                    std::ptr::null(),
                )
            };
            let file = paths::data_dir().unwrap().join(format!(
                "last-chat-test-{:?}.json",
                windows::Win32::System::Com::CoCreateGuid().unwrap()
            ));
            let window = create_window();
            let mut app = App::new(window, Server::launch(0).unwrap());
            app.last_chat = Some(paths::LastChat::load(file.clone()));
            app.select("newer-chat".to_owned());
            app.select("older-chat".to_owned());
            app.select(String::new());
            DestroyWindow(window);
            drop(app);

            let window = create_window();
            let mut reopened = App::new(window, Server::launch(0).unwrap());
            reopened.last_chat = Some(paths::LastChat::load(file.clone()));
            assert_eq!(
                reopened.last_chat.as_ref().unwrap().id(),
                Some("older-chat")
            );
            reopened.pending.insert(1000, Pending::List(false));
            reopened.response(
                1000,
                &json!({"result":{"data":[{"id":"newer-chat","name":"Newer chat"}],"nextCursor":"second"}}),
            );
            assert!(reopened.selected.is_empty());
            let next = reopened
                .pending
                .iter()
                .find_map(|(&id, pending)| matches!(pending, Pending::List(true)).then_some(id))
                .unwrap();
            reopened.response(
                next,
                &json!({"result":{"data":[{"id":"older-chat","name":"Older chat"}]}}),
            );
            assert_eq!(reopened.selected, "older-chat");
            assert_eq!(text(reopened.heading), "Older chat");
            assert!(!reopened.initial_list);
            DestroyWindow(window);
            drop(reopened);

            let window = create_window();
            let mut reopened = App::new(window, Server::launch(0).unwrap());
            reopened.last_chat = Some(paths::LastChat::load(file.clone()));
            reopened.pending.insert(1000, Pending::List(false));
            reopened.response(
                1000,
                &json!({"result":{"data":[{"id":"newer-chat","name":"Newer chat"}]}}),
            );
            assert_eq!(reopened.selected, "newer-chat");
            assert_eq!(paths::LastChat::load(file.clone()).id(), Some("newer-chat"));
            DestroyWindow(window);
            std::fs::remove_file(file).unwrap();
        }
    }

    unsafe fn transcript_index(edit: H, needle: &str) -> isize {
        use windows::{
            core::PCWSTR,
            Win32::UI::Controls::RichEdit::{CHARRANGE, EM_FINDTEXTEXW, FINDTEXTEXW},
        };
        let value = wide(needle);
        let mut query = FINDTEXTEXW {
            chrg: CHARRANGE {
                cpMin: 0,
                cpMax: -1,
            },
            lpstrText: PCWSTR(value.as_ptr()),
            ..Default::default()
        };
        let index = SendMessageW(edit, EM_FINDTEXTEXW, 1, &mut query as *mut _ as isize);
        assert!(index >= 0, "missing {needle}");
        index
    }

    unsafe fn character_position(edit: H, index: isize) -> POINT {
        let mut point: POINT = zeroed();
        SendMessageW(edit, EM_POSFROMCHAR, &mut point as *mut _ as usize, index);
        point
    }

    unsafe fn transcript_position(edit: H, needle: &str) -> POINT {
        character_position(edit, transcript_index(edit, needle))
    }

    #[test]
    fn search_jumps_to_the_requested_occurrence_in_the_requested_message() {
        unsafe {
            let window = make_resume_test_window();
            let mut app = App::new(window, Server::launch(0).unwrap());
            app.layout();
            let first = "Earlier message mentions sample.";
            let target = "First sample in this reply, then the second sample.";
            app.history.update("earlier", "You", first, false);
            app.history.update("target", "Codex", target, false);
            set(app.search, "sample");
            app.jump_to_search_hit(chat_search::Hit {
                item: "target".into(),
                snippet: target.into(),
                occurrence: 1,
            });
            app.render();
            assert!(app.search_jump.is_none());
            let mut start = 0u32;
            let mut end = 0u32;
            SendMessageW(app.output, EM_GETSEL, (&mut start as *mut u32) as usize, (&mut end as *mut u32) as isize);
            let expected = transcript_index(app.output, "the second sample") as u32 + "the second ".len() as u32;
            assert_eq!((start, end), (expected, expected + 6));
            DestroyWindow(window);
        }
    }

    #[test]
    fn transcript_list_continuations_align_with_item_text() {
        unsafe {
            let window = CreateWindowExW(
                0,
                wide("STATIC").as_ptr(),
                std::ptr::null(),
                WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
                0,
                0,
                790,
                770,
                0,
                0,
                GetModuleHandleW(std::ptr::null()),
                std::ptr::null(),
            );
            let mut app = App::new(window, Server::launch(0).unwrap());
            app.layout();
            let sample = format!(
                "Intro paragraph\n\n- Bullet lead {}\n  Explicit continuation\n  - Nested item\n\n1. First numbered item\n12. Numbered lead {}\n\nTrailing paragraph",
                "with more words to force a wrap ".repeat(4),
                "with more words to force a wrap ".repeat(4),
            );
            app.history.update("list", "Codex", &sample, false);
            app.render();
            let edit = app.output;
            let intro = transcript_position(edit, "Intro paragraph");
            let bullet = transcript_position(edit, "Bullet lead");
            assert!(bullet.x > intro.x);
            assert_eq!(
                transcript_position(edit, "Explicit continuation").x,
                bullet.x
            );
            assert!(transcript_position(edit, "Nested item").x > bullet.x);
            assert_eq!(transcript_position(edit, "Trailing paragraph").x, intro.x);
            assert_eq!(
                transcript_position(edit, "First numbered item").x,
                transcript_position(edit, "Numbered lead").x
            );

            for lead in ["Bullet lead", "Numbered lead"] {
                let index = transcript_index(edit, lead);
                let paragraph = character_position(edit, index);
                let visual_line = SendMessageW(edit, WM_USER + 54, 0, index);
                let next_line = SendMessageW(edit, EM_LINEINDEX, (visual_line + 1) as usize, 0);
                assert!(next_line > index);
                let continuation = character_position(edit, next_line);
                assert!(continuation.y > paragraph.y);
                assert_eq!(continuation.x, paragraph.x, "{lead} wrap alignment");
            }
            DestroyWindow(window);
        }
    }

    #[test]
    fn table_keeps_long_store_link_aligned_at_minimum_width() {
        unsafe {
            let window = CreateWindowExW(
                0,
                wide("STATIC").as_ptr(),
                std::ptr::null(),
                WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
                0,
                0,
                790,
                770,
                0,
                0,
                GetModuleHandleW(std::ptr::null()),
                std::ptr::null(),
            );
            let mut app = App::new(window, Server::launch(0).unwrap());
            app.layout();
            ShowWindow(window, SW_SHOWNOACTIVATE);
            app.history
                .item(&json!({"id":"prompt","type":"userMessage","content":[
                    {"type":"text","text":"Show a table of sample parts.&#x20;\n\nInclude prices."}
                ]}));
            app.history.update("table", "Codex", concat!(
                "| Store | Deal |\n|---|---|\n",
                "| [SampleComponentStore.com](https://example.com/products/compact-steel-bracket) | Compact steel brackets **$0.15 each** ($13.50 for 90) |\n",
                "| [North Pier](https://example.com/store/north-pier) | Acrylic spacers **$3.60 for 18** ($18 for 90) |\n",
                "| [West Point](https://example.org/catalog/west-point) | Assorted fasteners **from $8.82** |\n",
                "| [East Bay](https://example.com/store/east-bay) | Cabinet hinges **$14.40 for 36** |\n",
                "| [South Ridge](https://example.org/catalog/south-ridge) | Nylon washers **$14 for 36** |\n",
                "| [Broadway Parts](https://example.com/store/broadway) | Selected sample packs **up to 20% off** |",
            ), false);
            let body = &mut app.history.messages.last_mut().unwrap().2;
            body.insert_str(0, "**Sample parts pricing** — prices before shipping\n\n");
            body.push_str("\n\n**More options:** [Sample supply catalog](https://example.org/catalog) lists additional sizes at separate prices.");
            app.render();
            assert!(!text(app.output).contains("&#x20;"));
            let position = |needle| transcript_position(app.output, needle);
            let store = position("SampleComponentStore");
            let domain_end = position(".com");
            let deal = position("Compact steel brackets");
            assert_eq!(store.y, domain_end.y);
            assert_eq!(store.y, deal.y);
            assert!(domain_end.x < deal.x);
            DestroyWindow(window);
        }
    }

    #[test]
    fn comparison_reflows_and_keeps_prices_on_one_line() {
        unsafe {
            let window = CreateWindowExW(
                0,
                wide("STATIC").as_ptr(),
                std::ptr::null(),
                WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
                0,
                0,
                790,
                770,
                0,
                0,
                GetModuleHandleW(std::ptr::null()),
                std::ptr::null(),
            );
            let mut app = App::new(window, Server::launch(0).unwrap());
            app.layout();
            app.history.update("table", "Codex", concat!(
                "**Sample comparison:** The standard roller bearing is **$0.23 each**. The plain steel bearing costs **$0.15 each**.\n\n",
                "| Budget roller bearing | Price each | Pack price | Weight | Size | Notes |\n",
                "|---|---:|---:|---:|---:|---|\n",
                "| [Plain Steel](https://example.com/products/plain-steel) | **$0.15** | $0.15 × 1 | 37g | 3 | Light, uncoated finish |\n",
                "| [Shielded Steel V2](https://example.com/products/shielded-steel-v2) | $0.20 | $2.00 × 10 | 45g | 3 | Light with a protective shield |\n",
                "| [Series V3 Amber Bearing Pro](https://example.com/products/series-v3-amber-bearing-pro) | $0.20 | $8.99 × 45 | 50g | 5 | Medium, sealed for dusty workspaces |\n",
                "| [Enclosed Brass](https://example.com/products/enclosed-brass) | $0.20 | $7.20 × 36 | 50g | 5 | Medium, pre-lubricated |\n",
                "| [Standard Roller Bearing](https://example.com/products/standard-roller) | $0.23 | $4.14 × 18 | 50g | 5 | Medium, with smooth motion |\n",
                "| [Compact Ceramic](https://example.com/products/compact-ceramic) | $0.26 | $4.68 × 18 | 40g | 5 | Light, corrosion resistant |\n\n",
                "Sample prices exclude shipping and tax.",
            ), false);
            app.render();
            let output = app.output;
            let position = |needle| transcript_position(output, needle);
            let product = position("Series V3 Amber");
            let price = position("$8.99");
            assert!(product.y < price.y);
            assert_eq!(position("× 45").y, price.y);
            assert!(position("Sample prices").y > position("corrosion resistant").y);
            assert_eq!(
                app.transcript_actions
                    .iter()
                    .filter(|action| matches!(action, document::Action::OpenLink(_)))
                    .count(),
                6
            );

            SetWindowPos(window, 0, 0, 0, 1440, 770, SWP_NOMOVE | SWP_NOZORDER);
            app.resize();
            assert_eq!(position("Series V3 Amber").y, position("$8.99").y);
            assert_eq!(position("× 45").y, position("$8.99").y);
            DestroyWindow(window);
        }
    }

    #[test]
    fn table_at_end_of_a_reply_does_not_capture_a_later_prompt_or_stream() {
        unsafe {
            let window = CreateWindowExW(
                0,
                wide("STATIC").as_ptr(),
                std::ptr::null(),
                WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
                0,
                0,
                790,
                770,
                0,
                0,
                GetModuleHandleW(std::ptr::null()),
                std::ptr::null(),
            );
            let mut app = App::new(window, Server::launch(0).unwrap());
            app.layout();
            let edit = app.output;
            let position = |sample| transcript_position(edit, sample);
            let table = concat!(
                "| Product | Price each | Pack price | Weight | Pins | Description |\n",
                "| --- | ---: | ---: | ---: | ---: | --- |\n",
                "| [First choice](https://example.com/first) | $0.15 | $15.00 × 100 | 37g | 3 | Very light with a smooth feel and full travel |\n",
                "| [Second choice](https://example.com/second) | $0.20 | $20.00 × 100 | 45g | 5 | Medium weight with 4 mm travel and a smooth feel |",
            );
            app.history.update("table", "Codex", table, false);
            app.render();
            app.history
                .update("prompt", "You", "Compare both options.", false);
            app.history.update(
                "reply",
                "Codex",
                "The next reply begins at the left edge",
                true,
            );
            app.dirty = true;
            app.render();
            app.history.update(
                "reply",
                "Codex",
                " and can use the full reading column.\n\n",
                true,
            );
            app.history.update("reply", "Codex", table, true);
            app.history.update(
                "reply",
                "Codex",
                "\n\nThe caption also starts on the left.",
                true,
            );
            app.dirty = true;
            app.render();

            for width in [790, 1440] {
                SetWindowPos(window, 0, 0, 0, width, 770, SWP_NOMOVE | SWP_NOZORDER);
                app.resize();
                let mut format: RECT = zeroed();
                SendMessageW(edit, EM_GETRECT, 0, &mut format as *mut _ as isize);
                let reply = position("The next reply");
                let caption = position("The caption");
                let prompt = position("Compare both options.");
                assert_eq!(reply.x, format.left, "reply at window width {width}");
                assert_eq!(caption.x, format.left, "caption at window width {width}");
                assert!(prompt.x > (format.left + format.right) / 2);
                assert!(prompt.y < reply.y && caption.y > reply.y);
            }
            DestroyWindow(window);
        }
    }

    #[test]
    fn app_clicks_clear_only_the_current_chat_and_chat_rows_still_focus_the_composer() {
        unsafe {
            let window = CreateWindowExW(
                0,
                wide("STATIC").as_ptr(),
                std::ptr::null(),
                WS_OVERLAPPEDWINDOW,
                0,
                0,
                790,
                770,
                0,
                0,
                GetModuleHandleW(std::ptr::null()),
                std::ptr::null(),
            );
            let mut app = App::new(window, Server::launch(0).unwrap());
            app.rows = ["First", "Second", "Third", "Fourth"]
                .map(|id| (id.to_owned(), id.to_owned()))
                .into();
            app.groups = order::Groups::default();
            app.groups.closed[1] = false;
            app.selected = "First".to_owned();
            app.completed_chats = ["First", "Second", "Third"].map(str::to_owned).into();
            app.rebuild_list();
            app.layout();
            acknowledge_app_click(window, &MSG {
                hwnd: app.output, message: WM_MOUSEMOVE, ..zeroed()
            });
            app.acknowledge_completions();
            assert_eq!(app.completed_chats.len(), 3);
            let composer = app.input;
            APP.with(|state| *state.borrow_mut() = Some(app));
            CLICK_OWNER.set(window);
            let thread = GetWindowThreadProcessId(window, std::ptr::null_mut());
            let hook = SetWindowsHookExW(WH_GETMESSAGE, Some(observe_click), 0, thread);
            assert_ne!(hook, 0);
            PostMessageW(composer, WM_LBUTTONDOWN, 0, 0);
            let mut message: MSG = zeroed();
            assert_ne!(PeekMessageW(&mut message, composer, WM_LBUTTONDOWN, WM_LBUTTONDOWN, PM_REMOVE), 0);
            UnhookWindowsHookEx(hook);
            CLICK_OWNER.set(0);
            let mut app = APP.with(|state| state.borrow_mut().take().unwrap());
            assert_eq!(app.completed_chats, ["Second", "Third"].map(str::to_owned).into());
            let selection = SendMessageW(app.list, LB_GETCURSEL, 0, 0);
            let mut item: RECT = zeroed();
            assert!(
                SendMessageW(
                    app.list,
                    LB_GETITEMRECT,
                    selection as usize,
                    &mut item as *mut _ as isize
                ) >= 0
            );
            let click = (((item.top + item.bottom) / 2) as isize) << 16 | 5;
            set(app.input, "Saved draft");
            SetFocus(app.list);
            SendMessageW(app.list, WM_LBUTTONUP, 0, click);
            let mut message: MSG = zeroed();
            assert_ne!(
                PeekMessageW(
                    &mut message,
                    window,
                    order::FOCUS_COMPOSER,
                    order::FOCUS_COMPOSER,
                    PM_REMOVE
                ),
                0
            );
            assert_eq!(message.wParam as H, app.list);
            app.focus_composer_for_selected_row(message.lParam as usize);
            assert_eq!(GetFocus(), app.input);
            assert_eq!(text(app.input), "Saved draft");
            assert!(!app.completed_chats.contains("First"));
            assert_eq!(app.selected, "First");

            app.update_completion_badge("First", true);
            let active = RunningChat {
                history: History::default(),
                turn: "running".into(),
                diff: String::new(),
                workspace: app.workspace.clone(),
                inherited: Choice::default(),
            };
            app.background.insert("Fourth".to_owned(), active);
            let second = (0..SendMessageW(app.list, LB_GETCOUNT, 0, 0))
                .find(|&row| order::item(app.list, row) == 1)
                .unwrap();
            let list = app.list;
            assert_ne!(SendMessageW(list, LB_GETITEMRECT, second as usize, &mut item as *mut _ as isize), LB_ERR as isize);
            APP.with(|state| *state.borrow_mut() = Some(app));
            let click = (((item.top + item.bottom) / 2) as isize) << 16 | 5;
            acknowledge_app_click(window, &MSG { hwnd: list, message: WM_LBUTTONDOWN, lParam: click, ..zeroed() });
            let mut app = APP.with(|state| state.borrow_mut().take().unwrap());
            assert!(app.completed_chats.contains("First"));
            app.select("Second".to_owned());
            assert_eq!(app.selected, "Second");
            assert_eq!(app.completed_chats, ["First", "Third"].map(str::to_owned).into());
            assert!(app.chat_running("Fourth"));
            DestroyWindow(window);
        }
    }
    use std::time::{Duration, Instant};

    #[test]
    fn background_turns_keep_their_own_transcript_and_status() {
        unsafe {
            let w = CreateWindowExW(
                0,
                wide("STATIC").as_ptr(),
                wide("Concurrency test").as_ptr(),
                WS_OVERLAPPED,
                0,
                0,
                900,
                700,
                0,
                0,
                GetModuleHandleW(std::ptr::null()),
                std::ptr::null(),
            );
            let mut app = App::new(w, Server::launch(0).unwrap());
            app.rows = vec![
                ("chat-a".into(), "Chat A".into()),
                ("chat-b".into(), "Chat B".into()),
            ];
            app.selected = "chat-a".into();
            app.resumed = true;
            app.online = true;
            app.event(json!({"method":"turn/started","params":{"threadId":"chat-a","turn":{"id":"turn-a"}}}));
            app.controls();
            assert!(app.can_new_chat());
            assert_eq!(GetDlgItem(w, NEW as i32), 0);
            app.event(json!({"method":"item/started","params":{"threadId":"chat-a","turnId":"turn-a","item":{"id":"compact-a","type":"contextCompaction"}}}));
            assert_eq!(text(app.status), "Compacting.");
            app.advance_progress();
            assert_eq!(text(app.status), "Compacting..");

            app.select("chat-b".into());
            assert!(app.chat_running("chat-a"));
            assert!(!app.busy);
            app.loading = false;
            app.resumed = true;
            app.event(json!({"method":"turn/started","params":{"threadId":"chat-b","turn":{"id":"turn-b"}}}));
            assert_eq!(text(app.status), "Working.");
            app.event(json!({"method":"item/agentMessage/delta","params":{"threadId":"chat-a","itemId":"item-a","delta":"Answer for A"}}));
            app.event(json!({"method":"item/agentMessage/delta","params":{"threadId":"chat-b","itemId":"item-b","delta":"Answer for B"}}));
            assert_eq!(app.history.messages[0].2, "Answer for B");

            app.select("chat-a".into());
            assert!(app.busy && app.resumed && !app.loading);
            assert_eq!(text(app.status), "Compacting.");
            app.event(json!({"method":"item/completed","params":{"threadId":"chat-a","turnId":"turn-a","item":{"id":"compact-a","type":"contextCompaction"}}}));
            assert_eq!(text(app.status), "Working.");
            assert_eq!(app.live_turn, "turn-a");
            assert_eq!(app.history.messages[0].2, "Answer for A");
            app.event(json!({"method":"turn/completed","params":{"threadId":"chat-b","turn":{"id":"turn-b","status":"completed"}}}));
            assert!(app.busy && !app.chat_running("chat-b"));
            assert!(
                app.completed_chats.contains("chat-b") && !app.completed_chats.contains("chat-a")
            );
            app.event(json!({"method":"turn/completed","params":{"threadId":"chat-a","turn":{"id":"turn-a","status":"completed"}}}));
            assert!(!app.busy);
            assert!(app.completed_chats.contains("chat-a"));

            set(app.input, "Keep this draft");
            app.pending.insert(9999, Pending::Resume);
            app.response(
                9999,
                &json!({"error":{"message":"thread chat-a already has an active writer"}}),
            );
            assert_eq!(text(app.input), "Keep this draft");
            assert_eq!(text(app.status), "Chat busy");
            assert!(app.writer_retry.is_some());
            set(app.input, "Edited draft");
            app.action(INPUT_ID, EN_CHANGE);
            assert!(app.writer_retry.is_none());
            assert_eq!(text(app.input), "Edited draft");
            DestroyWindow(w);
        }
    }

    #[test]
    fn confirming_question_steers_busy_turn_and_preserves_retry() {
        unsafe {
            let window = CreateWindowExW(
                0,
                wide("STATIC").as_ptr(),
                std::ptr::null(),
                WS_OVERLAPPED,
                0,
                0,
                900,
                700,
                0,
                0,
                GetModuleHandleW(std::ptr::null()),
                std::ptr::null(),
            );
            let mut app = App::new(window, Server::launch(0).unwrap());
            app.online = true;
            app.selected = "question-test".into();
            app.busy = true;
            app.resumed = true;
            app.live_turn = "active".into();
            let item = "call_question";
            let key = questions::answer_key(item, 0);
            app.history.async_questions.insert(
                item.into(),
                vec![questions::AsyncQuestion {
                    title: "Choose?".into(),
                    options: vec!["One".into(), "Two".into()],
                }],
            );
            let choices = HashMap::from([(key.clone(), "Two".into())]);
            for success in [false, true] {
                assert!(app.can_submit_question_answers());
                app.submit_question_answers(item, &choices);
                let request = app
                    .pending
                    .iter()
                    .find_map(|(id, p)| {
                        matches!(p, Pending::QuestionSteer(chat, _) if chat == "question-test")
                            .then_some(*id)
                    })
                    .unwrap();
                assert!(!app.can_submit_question_answers());
                app.response(
                    request,
                    &if success {
                        json!({"result":{"turnId":"active"}})
                    } else {
                        json!({"error":{"message":"retry"}})
                    },
                );
                assert_eq!(app.history.question_answers.contains_key(&key), success);
                assert!(app.busy);
                assert_eq!(app.live_turn, "active");
                assert_eq!(app.queued_count(), 0);
            }
            assert_eq!(app.history.question_answers[&key], "Two");
            DestroyWindow(window);
        }
    }

    #[test]
    fn queued_followups_remain_with_their_chat_and_keep_new_drafts() {
        theme::test_follow_up_mode(false);
        unsafe {
            let window = CreateWindowExW(
                0,
                wide("STATIC").as_ptr(),
                std::ptr::null(),
                WS_OVERLAPPED,
                0,
                0,
                900,
                700,
                0,
                0,
                GetModuleHandleW(std::ptr::null()),
                std::ptr::null(),
            );
            let mut app = App::new(window, Server::launch(0).unwrap());
            app.online = true;
            app.selected = "queue-test-a".into();
            app.busy = true;
            app.resumed = true;
            app.live_turn = "active".into();
            set(app.input, "First follow-up");
            app.send();
            set(app.input, "Second follow-up");
            app.send();
            assert_eq!(app.queued_count(), 2);
            assert!(text(app.input).is_empty());
            app.select("queue-test-b".into());
            set(app.input, "Unrelated draft");
            app.event(json!({"method":"turn/completed","params":{"threadId":"queue-test-a","turn":{"id":"active","status":"completed"}}}));
            assert_eq!(app.followups["queue-test-a"].len(), 2);
            assert!(app.chat_running("queue-test-a"));
            let request = app
                .pending
                .iter()
                .find_map(|(id, request)| {
                    matches!(request, Pending::Queued(chat) if chat == "queue-test-a")
                        .then_some(*id)
                })
                .expect("The running chat submitted its next queued follow-up");
            app.response(request, &json!({"result":{"turn":{"id":"queued-first"}}}));
            assert_eq!(app.followups["queue-test-a"].len(), 1);
            assert_eq!(text(app.input), "Unrelated draft");
            app.event(json!({"method":"turn/completed","params":{"threadId":"queue-test-a","turn":{"id":"queued-first","status":"interrupted"}}}));
            assert!(!app.chat_running("queue-test-a"));
            assert_eq!(app.followups["queue-test-a"].len(), 1);
            DestroyWindow(window);
        }
    }

    #[test]
    fn weekly_limit_uses_duration_and_meter_identity() {
        assert_eq!(
            weekly_remaining(
                &json!({"rateLimits":{"limitId":"codex","primary":{"windowDurationMins":10080,"usedPercent":65}}})
            ),
            Some(35)
        );
        assert_eq!(
            weekly_remaining(
                &json!({"rateLimits":{"primary":{"windowDurationMins":300,"usedPercent":1},"secondary":{"windowDurationMins":10080,"usedPercent":100}}})
            ),
            Some(0)
        );
        assert_eq!(
            weekly_remaining(
                &json!({"rateLimits":{"limitId":"other","secondary":{"windowDurationMins":10080,"usedPercent":5}}})
            ),
            None
        );
        assert_eq!(
            weekly_remaining(
                &json!({"rateLimits":{"primary":{"windowDurationMins":300,"usedPercent":25}}})
            ),
            None
        );
    }
    #[test]
    fn replay_matches_streamed_messages_and_patches() {
        let file = json!({"type":"fileChange","id":"f","changes":[{"path":"example.rs","kind":{"type":"update"},"diff":"@@ -1 +1 @@\n-old\n+new"}]});
        let reply = json!({"type":"agentMessage","id":"reply","text":"Hello world"});
        let mut history = History::load(
            &json!({"turns":[{"items":[{"type":"userMessage","id":"u","content":[{"type":"text","text":"Hello"}]},file,reply]}]}),
        );
        assert!(history.transcript().contains("You\nHello"));
        assert!(history.patches[0].1.contains("-old\n+new"));
        history.update("live", "Codex", "Hel", true);
        history.update("live", "Codex", "lo", true);
        history.item(&json!({"type":"agentMessage","id":"live","text":"Hello"}));
        assert_eq!(history.messages.last().unwrap().2, "Hello");
        assert_eq!(history.messages.len(), 3);
    }
    #[test]
    fn edited_existing_workspace_survives_reopen_and_reaches_turn() {
        unsafe {
            let w = CreateWindowExW(
                0,
                wide("STATIC").as_ptr(),
                std::ptr::null(),
                WS_OVERLAPPED,
                0,
                0,
                900,
                700,
                0,
                0,
                GetModuleHandleW(std::ptr::null()),
                std::ptr::null(),
            );
            let mut app = App::new(w, Server::launch(0).unwrap());
            app.layout();
            app.selected = format!("workspace-test-{}", std::process::id());
            app.set_folder(paths::DEFAULT_ROOT);
            let dir = std::env::current_exe()
                .unwrap()
                .parent()
                .unwrap()
                .to_owned();
            let dir = dir.to_str().unwrap();
            app.apply_workspace(dir);
            assert_eq!(Choice::workspace(&app.selected).as_deref(), Some(dir));
            assert_eq!(app.turn_params()["cwd"], dir);
            app.apply_workspace("not an absolute path");
            assert_eq!(&app.workspace, dir);
            assert_eq!(text(app.project_label), footer::compact(dir));
            let dest = paths::chat_settings()
                .unwrap()
                .join(format!("{}.cwd", app.selected));
            std::fs::remove_file(dest).unwrap();
            DestroyWindow(w);
        }
    }
    #[test]
    fn work_details_begin_collapsed_and_copy_targets_keep_exact_code() {
        unsafe {
            let w = CreateWindowExW(
                0,
                wide("STATIC").as_ptr(),
                wide("Action test").as_ptr(),
                WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
                0,
                0,
                1100,
                720,
                0,
                0,
                GetModuleHandleW(std::ptr::null()),
                std::ptr::null(),
            );
            let mut app = App::new(w, Server::launch(0).unwrap());
            app.layout();
            ShowWindow(w, SW_SHOWNOACTIVATE);
            app.workspace = env!("CARGO_MANIFEST_DIR").into();
            app.history = History::load(
                &json!({"turns":[{"id":"turn-test","status":"completed","durationMs":8250,
                "items":[{"type":"userMessage","id":"prompt","content":[{"type":"text","text":"Check this"}]},
                         {"type":"reasoning","id":"private","content":["PRIVATE REASONING"]},
                         {"type":"agentMessage","id":"update","phase":"commentary","text":"Public progress update"},
                         {"type":"agentMessage","id":"final","phase":"final_answer","text":"Final reply
~~~rust
let value = 7;
~~~
See **[the guide](https://example.com/guide_(windows))**. Open [the manifest](./Cargo.toml)."}]}]}),
            );
            app.render();
            let collapsed = text(app.output);
            assert!(collapsed.contains("Worked for 9s") && collapsed.contains("Final reply"));
            assert!(
                !collapsed.contains("Public progress update")
                    && !collapsed.contains("PRIVATE REASONING")
            );
            assert!(
                matches!(&app.transcript_actions[1], document::Action::CopyCode(code) if code == "let value = 7;")
            );
            #[repr(C)]
            struct FindText {
                start: i32,
                end: i32,
                caption: *const u16,
                found: [i32; 2],
            }
            #[repr(C)]
            #[derive(Clone, Copy)]
            struct CharacterFormat {
                size: u32,
                mask: u32,
                effects: u32,
                height: i32,
                offset: i32,
                color: u32,
                charset: u8,
                pitch: u8,
                face: [u16; 32],
            }
            let caption = wide("Worked for");
            let mut query = FindText {
                start: 0,
                end: -1,
                caption: caption.as_ptr(),
                found: [-1; 2],
            };
            let result = SendMessageW(
                app.output,
                WM_USER + 124,
                1,
                (&mut query as *mut FindText) as isize,
            );
            assert!(result >= 0);
            SendMessageW(app.output, WM_USER + 55, 0, query.found.as_ptr() as isize);
            let mut style: CharacterFormat = zeroed();
            style.size = std::mem::size_of_val(&style) as u32;
            SendMessageW(
                app.output,
                WM_USER + 58,
                1,
                (&mut style as *mut CharacterFormat) as isize,
            );
            assert_eq!(style.effects & 4, 0, "work caption underlined");
            assert_eq!(
                style.effects & 32,
                0,
                "Rich Edit still treats the caption as a link"
            );
            let muted = theme::color(167 | (195 << 8) | (212 << 16));
            assert!(
                style.color & 255 < muted & 255,
                "work caption did not darken"
            );
            let middle = (query.found[0] + query.found[1]) / 2;
            SendMessageW(app.output, EM_SETSEL, middle as usize, middle as isize);
            assert_eq!(
                document::inline_action_at(app.output, None).map(|work| work.action),
                Some(0)
            );
            let mut caption_point: POINT = zeroed();
            SendMessageW(
                app.output,
                EM_POSFROMCHAR,
                &mut caption_point as *mut POINT as usize,
                middle as isize,
            );
            caption_point.y += 3;
            assert_eq!(
                document::inline_action_at(app.output, Some(caption_point)).map(|work| work.action),
                Some(0)
            );
            let click = ((caption_point.y as u16 as isize) << 16) | caption_point.x as u16 as isize;
            SendMessageW(app.output, WM_MOUSEMOVE, 0, click);
            let mut brighter = style;
            SendMessageW(app.output, WM_USER + 55, 0, query.found.as_ptr() as isize);
            SendMessageW(
                app.output,
                WM_USER + 58,
                1,
                (&mut brighter as *mut CharacterFormat) as isize,
            );
            assert!(
                brighter.color & 255 > style.color & 255,
                "hover did not brighten the caption"
            );
            SendMessageW(app.output, WM_MOUSELEAVE, 0, 0);
            SendMessageW(app.output, EM_SETSEL, middle as usize, middle as isize);
            SendMessageW(app.output, WM_LBUTTONDOWN, 1, click);
            SendMessageW(app.output, WM_LBUTTONUP, 0, click);
            let mut received: MSG = zeroed();
            assert_ne!(
                PeekMessageW(
                    &mut received,
                    w,
                    INLINE_ACTION_AT,
                    INLINE_ACTION_AT,
                    PM_REMOVE
                ),
                0
            );
            assert_eq!((received.wParam, received.lParam), (0, app.output));
            caption_point.x += 300;
            assert_eq!(
                document::inline_action_at(app.output, Some(caption_point)).map(|work| work.action),
                None
            );
            SendMessageW(app.output, EM_SETSEL, 0, 0);
            // Rich Edit's normal WM_GETTEXT may include hidden hyperlink instructions.
            #[repr(C, packed(4))]
            struct VisibleText {
                bytes: u32,
                flags: u32,
                codepage: u32,
                default_character: *const u8,
                used_default_character: *mut i32,
            }
            let mut buffer = vec![0u16; 2048];
            let request = VisibleText {
                bytes: (buffer.len() * 2) as u32,
                flags: 8, // GT_NOHIDDENTEXT
                codepage: 1200,
                default_character: std::ptr::null(),
                used_default_character: std::ptr::null_mut(),
            };
            let len = SendMessageW(
                app.output,
                WM_USER + 94,
                (&request as *const VisibleText) as usize,
                buffer.as_mut_ptr() as isize,
            );
            let visible = String::from_utf16_lossy(&buffer[..len.max(0) as usize]);
            assert!(visible.contains("See the guide."), "{visible:?}");
            assert!(!visible.contains("https://example.com"));
            assert!(!visible.contains(['\u{e010}', '\u{e011}']));
            SendMessageW(app.output, EM_SETSEL, 0, -1);
            let copied = document::plain_selection(app.output).expect("visible clipboard text");
            assert!(copied.contains("See the guide."), "{copied:?}");
            assert!(!copied.contains("lite://action/"));
            assert!(!copied.contains(['\u{e010}', '\u{e011}']));
            SendMessageW(app.output, EM_SETSEL, 0, 0);
            assert!(matches!(
                &app.transcript_actions[2],
                document::Action::SaveCode { code, language } if code == "let value = 7;" && language == "rust"
            ));
            assert!(matches!(
                &app.transcript_actions[3],
                document::Action::OpenLink(url) if url == "https://example.com/guide_(windows)"
            ));
            let rendered =
                document::transcript(app.output, &app.history, Path::new(&app.workspace), None, true);
            assert!(rendered.rtf.contains(r"\fldrslt \cf11\ul the guide"));
            let code_label = transcript_position(app.output, "rust");
            assert!(!collapsed.contains("Copy") && !collapsed.contains("Save"));
            let heading_line = SendMessageW(
                app.output,
                WM_USER + 54,
                0,
                transcript_index(app.output, "rust"),
            );
            let buttons: Vec<_> = document::inline_targets_with_bounds(app.output, heading_line)
                .into_iter()
                .filter(|(target, _)| target.is_code())
                .map(|(target, bounds)| (target.action, bounds))
                .collect();
            assert_eq!(buttons.len(), 2);
            let copy_button = buttons[0].1;
            let save_button = buttons[1].1;
            let code_line = transcript_position(app.output, "let value");
            let after_panel = transcript_position(app.output, "the guide");
            assert!(code_label.x < copy_button.left);
            assert_eq!(copy_button.right, save_button.left);
            assert!(
                ((copy_button.right - copy_button.left) - (save_button.right - save_button.left))
                    .abs()
                    <= 1
            );
            assert_eq!(copy_button.top, save_button.top);
            assert!(copy_button.top >= code_label.y + 9);
            assert!(copy_button.bottom < code_line.y && code_line.y < after_panel.y);
            unsafe extern "system" fn capture_context_link(
                window: H,
                message: u32,
                a: usize,
                b: isize,
                _: usize,
                data: usize,
            ) -> isize {
                if message == WM_NOTIFY
                    && b != 0
                    && (*(b as *const NMHDR)).code == document::EN_LINK
                {
                    let link = &*(b as *const document::LinkNotification);
                    let edit = link.header.hwndFrom;
                    if let Some((index, _)) = document::clicked_action(edit, link) {
                        *(data as *mut Option<usize>) = Some(index);
                        return 1;
                    }
                }
                windows_sys::Win32::UI::Shell::DefSubclassProc(window, message, a, b)
            }
            let mut context_action: Option<usize> = None;
            assert_ne!(
                windows_sys::Win32::UI::Shell::SetWindowSubclass(
                    w,
                    Some(capture_context_link),
                    81,
                    (&mut context_action as *mut Option<usize>) as usize,
                ),
                0
            );
            for (caption, action) in [("the guide", 3), ("the manifest", 4)] {
                let caption = wide(caption);
                let mut link_query = FindText {
                    start: 0,
                    end: -1,
                    caption: caption.as_ptr(),
                    found: [-1; 2],
                };
                assert!(
                    SendMessageW(
                        app.output,
                        WM_USER + 124,
                        1,
                        (&mut link_query as *mut FindText) as isize
                    ) >= 0
                );
                let mut point: POINT = zeroed();
                let center = (link_query.found[0] + link_query.found[1]) / 2;
                SendMessageW(
                    app.output,
                    EM_POSFROMCHAR,
                    (&mut point as *mut POINT) as usize,
                    center as isize,
                );
                let coords = (point.x + 1) as isize | (((point.y + 4) as isize) << 16);
                SendMessageW(app.output, WM_RBUTTONDOWN, 2, coords);
                SendMessageW(app.output, WM_RBUTTONUP, 0, coords);
                assert_eq!(context_action.take(), Some(action));
                SendMessageW(app.output, WM_LBUTTONDOWN, 1, coords);
                SendMessageW(app.output, WM_LBUTTONUP, 0, coords);
                assert_eq!(context_action.take(), Some(action));
            }
            for &(action, button) in &buttons {
                let coords = (button.left + 12) as isize
                    | ((((button.top + button.bottom) / 2) as isize) << 16);
                SendMessageW(app.output, WM_LBUTTONDOWN, 1, coords);
                SendMessageW(app.output, WM_LBUTTONUP, 0, coords);
                let mut received: MSG = zeroed();
                assert_ne!(
                    PeekMessageW(
                        &mut received,
                        w,
                        INLINE_ACTION_AT,
                        INLINE_ACTION_AT,
                        PM_REMOVE
                    ),
                    0,
                    "Toolbar action {action} did not activate"
                );
                assert_eq!((received.wParam, received.lParam), (action, app.output));
            }
            windows_sys::Win32::UI::Shell::RemoveWindowSubclass(w, Some(capture_context_link), 81);
            let mut bounds: RECT = zeroed();
            GetClientRect(app.output, &mut bounds);
            let screen = GetDC(app.output);
            let memory = CreateCompatibleDC(screen);
            let bitmap = CreateCompatibleBitmap(screen, bounds.right, bounds.bottom);
            let previous = SelectObject(memory, bitmap);
            SendMessageW(
                app.output,
                WM_PRINTCLIENT,
                memory as usize,
                PRF_CLIENT as isize,
            );
            let fill = appearance::highlight_color(appearance::COMPOSER, 10);
            for (_, button) in buttons {
                let middle = (button.left + button.right) / 2;
                assert_eq!(GetPixel(memory, middle, button.top + 2), fill);
            }
            let mut format: RECT = zeroed();
            SendMessageW(
                app.output,
                EM_GETRECT,
                0,
                (&mut format as *mut RECT) as isize,
            );
            assert!(
                surface::copy_target(
                    app.output,
                    POINT {
                        x: format.right - 8,
                        y: code_line.y + 3
                    }
                )
                .is_none(),
                "Assistant code panels cannot use the user-prompt hover copy control."
            );
            // Native link decoration can draw an underline even when the
            // character format says it is off. Check the painted pixels too.
            let mut caption_left: POINT = zeroed();
            let mut caption_right: POINT = zeroed();
            SendMessageW(
                app.output,
                EM_POSFROMCHAR,
                &mut caption_left as *mut POINT as usize,
                query.found[0] as isize,
            );
            SendMessageW(
                app.output,
                EM_POSFROMCHAR,
                &mut caption_right as *mut POINT as usize,
                query.found[1] as isize,
            );
            assert!(caption_right.x - caption_left.x >= 30);
            let mut painted_caption = false;
            for y in caption_left.y..(caption_left.y + 21).min(bounds.bottom) {
                let ink = (caption_left.x..caption_right.x)
                    .filter(|&x| GetPixel(memory, x, y) == style.color)
                    .count();
                painted_caption |= ink > 0;
                assert!(
                    ink < (caption_right.x - caption_left.x) as usize * 3 / 4,
                    "Rich Edit painted an underline through the work caption"
                );
            }
            assert!(painted_caption, "No work caption pixels were rendered");
            let link_blue = 91 | (165 << 8) | (255 << 16);
            let drawn_blue = (0..bounds.bottom.min(330))
                .any(|y| (0..bounds.right.min(380)).any(|x| GetPixel(memory, x, y) == link_blue));
            SelectObject(memory, previous);
            DeleteObject(bitmap);
            DeleteDC(memory);
            ReleaseDC(app.output, screen);
            assert!(drawn_blue, "No blue hyperlink pixels were rendered");
            assert!(!document::web_url("file:///C:/Windows/notepad.exe"));
            assert!(!document::web_url("https:///missing-host"));
            app.use_document_action(app.transcript_actions[0].clone());
            let expanded = text(app.output);
            assert!(
                expanded.contains("Public progress update") && expanded.contains("Final reply")
            );
            assert!(!expanded.contains("PRIVATE REASONING"));
            app.use_document_action(app.transcript_actions[0].clone());
            assert!(!text(app.output).contains("Public progress update"));

            app.extra.draft.items.push((
                "note.txt".into(),
                json!({"type":"text","text":"attached note"}),
            ));
            app.render();
            assert!(
                text(app.btn(CHIP_BASE)).contains("note.txt")
                    && IsWindowVisible(app.btn(CHIP_BASE)) != 0
            );
            app.action(CHIP_BASE, 0);
            assert!(app.extra.draft.items.is_empty() && IsWindowVisible(app.btn(CHIP_BASE)) == 0);

            app.rows = vec![
                ("one".into(), "Searchable title".into()),
                ("two".into(), "Different chat".into()),
            ];
            app.project_names
                .insert("project".into(), "Example project".into());
            app.chat_projects.insert("one".into(), "project".into());
            app.rebuild_list();
            assert_eq!(SendMessageW(app.list, LB_GETCOUNT, 0, 0), 4);
            set(app.search, "SEARCHABLE");
            app.rebuild_list();
            assert_eq!(SendMessageW(app.list, LB_GETCOUNT, 0, 0), 1);
            assert_eq!(order::item(app.list, 0), 0);
            DestroyWindow(w);
        }
    }

    #[test]
    fn generated_images_survive_history_reload_and_can_switch_the_primary_preview() {
        unsafe {
            let window = make_resume_test_window();
            let mut app = App::new(window, Server::launch(0).unwrap());
            app.layout();
            ShowWindow(window, SW_SHOWNOACTIVATE);
            let path = images::test_clipboard_bitmap();
            let image = |id| json!({
                "type":"imageGeneration", "id":id, "status":"completed", "savedPath":path
            });
            app.history = History::load(&json!({"turns":[{"id":"turn-art","status":"completed","items":[
                image("first"), image("second"),
                {"type":"agentMessage","id":"reply","phase":"final_answer","text":"Two designs"}
            ]}]}));
            app.history.generated_image("turn-art", &image("first"));
            app.dirty = true;
            app.render();

            let gallery = &app.history.galleries["gallery:turn-art"];
            assert_eq!(gallery.pictures.len(), 2);
            assert!(gallery.pictures[0].1.preview(true).is_some());
            let anchors = document::image_anchors(app.output, 2);
            assert_eq!(anchors.len(), 2);
            assert!(app.transcript_actions.iter().any(|action| {
                matches!(action, document::Action::ViewImage(id) if id == "gallery:turn-art")
            }));
            let second = app.transcript_actions.iter().position(|action| {
                matches!(action, document::Action::SelectImage(id, 1) if id == "gallery:turn-art")
            }).unwrap();
            let mut point: POINT = zeroed();
            SendMessageW(app.output, EM_POSFROMCHAR, &mut point as *mut POINT as usize, anchors[1].1);
            point.x += 66 + document::PROMPT_IMAGE_GAP + 10;
            point.y += document::PROMPT_IMAGE_TOP + 12;
            assert_eq!(surface::picture_action_at(app.output, point), Some(second));
            app.use_document_action(app.transcript_actions[second].clone());
            assert_eq!(app.history.galleries["gallery:turn-art"].selected, 1);
            assert!(text(app.output).contains("Two designs"));
            DestroyWindow(window);
            std::fs::remove_file(path).unwrap();
        }
    }

    #[test]
    fn image_attachments_paint_both_thumbnails_without_clipboard_metadata() {
        unsafe {
            let window = make_resume_test_window();
            let mut app = App::new(window, Server::launch(0).unwrap());
            app.layout();
            ShowWindow(window, SW_SHOWNOACTIVATE);
            let path = images::test_clipboard_bitmap();
            let attachment = json!({"type":"localImage","path":path});
            app.attach("Image".into(), attachment.clone());
            app.render();
            let chip = app.btn(CHIP_BASE);
            assert_eq!(text(chip), "Remove image");
            assert!(images::chip(chip).is_some());
            let mut tile: RECT = zeroed();
            GetClientRect(chip, &mut tile);
            assert_eq!(
                tile.right,
                images::chip(chip)
                    .unwrap()
                    .composer_tile_width(200, tile.bottom)
            );
            assert!(
                tile.right < 100,
                "preview tile reserves excessive horizontal space"
            );

            let output = app.output;
            let dc = GetDC(output);
            let memory = CreateCompatibleDC(dc);
            let mut client: RECT = zeroed();
            GetClientRect(output, &mut client);
            let bitmap = CreateCompatibleBitmap(dc, client.right, client.bottom);
            let previous = SelectObject(memory, bitmap);
            let has_red = || {
                (0..client.bottom).step_by(5).any(|y| {
                    (0..client.right).step_by(5).any(|x| {
                        let color = GetPixel(memory, x, y);
                        color != 0xffff_ffff
                            && (color & 0xff) > 175
                            && ((color >> 8) & 0xff) < 70
                            && ((color >> 16) & 0xff) < 60
                    })
                })
            };
            let draw = DRAWITEMSTRUCT {
                CtlID: CHIP_BASE as u32,
                hDC: memory,
                hwndItem: chip,
                rcItem: tile,
                ..zeroed()
            };
            assert_eq!(appearance::draw(&draw as *const _ as isize), 1);
            assert!(has_red(), "composer thumbnail did not paint the image");
            PatBlt(memory, 0, 0, client.right, client.bottom, BLACKNESS);
            app.history.item(&json!({"type":"userMessage","id":"image-prompt","content":[
                {"type":"text","text":"# Files mentioned by the user:\n\n## codex-clipboard-imagenamehere.png\nImage attachment: true\n\n## My request:\nVisible caption.\n\n"},
                {"type":"text","text":"<image name=[Image #1] path=\"C:\\CodexLite\\codex-clipboard-imagenamehere.png\">"},
                attachment.clone(),
                attachment
            ]}));
            app.dirty = true;
            app.render();
            assert_eq!(app.history.messages.last().unwrap().2, "Visible caption.\n");
            assert!(!text(output).contains("codex-clipboard"));
            assert!(!text(output).contains("localImage"));
            SendMessageW(output, WM_PRINTCLIENT, memory as usize, PRF_CLIENT as isize);
            assert!(has_red(), "transcript thumbnail did not paint the image");
            let caption = transcript_position(output, "Visible caption.");
            let is_red = |x, y| {
                let color = GetPixel(memory, x, y);
                color != 0xffff_ffff
                    && (color & 0xff) > 175
                    && ((color >> 8) & 0xff) < 70
                    && ((color >> 16) & 0xff) < 60
            };
            let last_image_row = (0..caption.y)
                .rev()
                .find(|&y| is_red(caption.x + 10, y))
                .expect("transcript thumbnail above its caption");
            let caption_gap = caption.y - last_image_row - 1;
            assert!(
                (document::PROMPT_IMAGE_BOTTOM..=16).contains(&caption_gap),
                "unexpected gap below thumbnails: {caption_gap}px"
            );

            let red_columns: Vec<_> = (0..client.right)
                .filter(|&x| is_red(x, last_image_row))
                .collect();
            assert_eq!(red_columns.len(), 2 * 80);
            assert_eq!(
                red_columns[80] - red_columns[79] - 1,
                document::PROMPT_IMAGE_GAP
            );
            app.extra.sent();
            app.render();
            assert!(images::chip(chip).is_none());
            SelectObject(memory, previous);
            DeleteObject(bitmap);
            DeleteDC(memory);
            ReleaseDC(output, dc);
            DestroyWindow(window);
            std::fs::remove_file(path).unwrap();
        }
    }

    #[test]
    fn transcript_links_show_the_pointing_hand_cursor() {
        unsafe {
            let window = make_resume_test_window();
            let mut app = App::new(window, Server::launch(0).unwrap());
            app.layout();
            app.history.update(
                "reply", "Codex", "Read [the article](https://example.com) today.", false,
            );
            app.render();
            let edit = app.output;
            for (label, expected) in [("the article", IDC_HAND), ("today", IDC_IBEAM)] {
                let pos = transcript_position(edit, label);
                let point = POINT { x: pos.x + 2, y: pos.y + 3 };
                assert_eq!(surface::text_cursor_at(edit, point, false), expected, "{label}");
            }
            DestroyWindow(window);
        }
    }

    #[test]
    fn blue_transcript_text_without_links_shows_the_pointing_hand() {
        unsafe {
            let window = make_resume_test_window();
            let app = App::new(window, Server::launch(0).unwrap());
            app.layout();
            let edit = app.output;
            document::display(
                edit,
                r"{\rtf1\ansi{\colortbl;\red10\green35\blue80;\red170\green211\blue230;\red223\green242\blue248;\red160\green30\blue190;}\fs24\cf1 Navy\cf2  Sky\cf3  Neutral\cf4  Purple\cf2  End\line Plain}"
                    .into(),
            );
            let previous = GetCursor();
            for (label, expected) in [
                ("Navy", IDC_HAND),
                ("Sky", IDC_HAND),
                ("Neutral", IDC_IBEAM),
                ("Purple", IDC_IBEAM),
                ("End", IDC_HAND),
            ] {
                let pos = transcript_position(edit, label);
                let point = POINT { x: pos.x + 2, y: pos.y + 5 };
                let coordinates = (point.x as isize & 0xffff) | (point.y as isize) << 16;
                SendMessageW(edit, WM_MOUSEMOVE, 0, coordinates);
                assert_eq!(GetCursor(), LoadCursorW(0, expected), "{label}");
            }
            let last = character_position(edit, transcript_index(edit, "End") + 2);
            assert_eq!(
                surface::text_cursor_at(edit, POINT { x: last.x + 2, y: last.y + 5 }, false),
                IDC_HAND,
            );
            assert_eq!(
                surface::text_cursor_at(edit, POINT { x: last.x + 45, y: last.y + 5 }, false),
                IDC_IBEAM,
            );
            SetCursor(previous);
            DestroyWindow(window);
        }
    }

    #[test]
    fn content_hover_keeps_text_cursor_without_searching_the_transcript() {
        unsafe extern "system" fn count_searches(
            h: H, message: u32, w: usize, l: isize, _: usize, count: usize,
        ) -> isize {
            if message == windows::Win32::UI::Controls::RichEdit::EM_FINDTEXTEXW {
                *(count as *mut usize) += 1;
            }
            windows_sys::Win32::UI::Shell::DefSubclassProc(h, message, w, l)
        }
        unsafe {
            let window = make_resume_test_window();
            let mut app = App::new(window, Server::launch(0).unwrap());
            app.layout();
            app.history.update("prompt", "You", "Example prompt", false);
            app.history.update("reply", "Codex", "Plain reply text.", false);
            app.render();
            let reply = transcript_position(app.output, "Plain reply text.");
            let mut searches = 0usize;
            windows_sys::Win32::UI::Shell::SetWindowSubclass(
                app.output, Some(count_searches), 1, &mut searches as *mut _ as usize,
            );
            let before = SetCursor(LoadCursorW(0, IDC_WAIT));
            let expected = LoadCursorW(0, IDC_IBEAM);
            let mut cursors = Vec::new();
            for x in reply.x + 2..reply.x + 14 {
                let position = (x as isize & 0xffff) | ((reply.y + 3) as isize) << 16;
                SendMessageW(app.output, WM_MOUSEMOVE, 0, position);
                cursors.push(GetCursor());
            }
            SetCursor(LoadCursorW(0, IDC_WAIT));
            let handled = SendMessageW(app.input, WM_SETCURSOR, app.input as usize, HTCLIENT as isize);
            let input_cursor = GetCursor();
            SetCursor(before);
            DestroyWindow(window);
            assert_eq!(searches, 0);
            assert!(cursors.iter().all(|&cursor| cursor == expected));
            assert_eq!(handled, 1);
            assert_eq!(input_cursor, expected);
        }
    }

    #[test]
    fn reply_copy_is_below_the_left_edge_and_keeps_the_full_reply() {
        unsafe extern "system" fn record_copy(
            h: H, message: u32, w: usize, l: isize, _: usize, data: usize,
        ) -> isize {
            if message == INLINE_ACTION_AT {
                *(data as *mut Option<(usize, H)>) = Some((w, l));
                return 0;
            }
            windows_sys::Win32::UI::Shell::DefSubclassProc(h, message, w, l)
        }
        unsafe {
            let window = make_resume_test_window();
            let mut app = App::new(window, Server::launch(0).unwrap());
            app.layout();
            ShowWindow(window, SW_SHOWNOACTIVATE);
            let mut requested: Option<(usize, H)> = None;
            windows_sys::Win32::UI::Shell::SetWindowSubclass(
                window, Some(record_copy), 1, &mut requested as *mut _ as usize,
            );
            let edit = app.output;
            let body = concat!(
                "**Reply heading**\n\n| Store | Notes |\n| --- | --- |\n",
                "| CardTrader | Singles |\n| Cardmarket | Auctions |\n",
                "| Whatnot | Live sales |\n| Mercari | Listings |\n",
                "| [Fanatics Collect](https://example.org/) | Higher-end cards |"
            );
            app.history.update("first", "Codex", body, false);
            app.history.reply_turns.insert("first".into(), "completed-first".into());
            app.history.update("prompt", "You", "Follow-up question.", false);
            app.history.update("last", "Codex", "Second reply.", false);
            app.render();
            for (text, expected) in [("Reply heading", body), ("Second reply.", "Second reply.")] {
                let start = transcript_position(edit, text);
                let point = POINT { x: start.x + 3, y: start.y + 3 };
                let (bounds, action) = document::reply_copy_target(edit, point).expect("reply footer");
                let mut column: RECT = zeroed();
                SendMessageW(edit, EM_GETRECT, 0, &mut column as *mut _ as isize);
                assert_eq!(bounds.left, column.left);
                let last = if expected == body { transcript_position(edit, "Fanatics Collect") } else { start };
                assert!(bounds.top >= last.y + theme::font_sizes().0 as i32,
                    "reply footer {:?} overlaps the last line at {}", bounds.top, last.y);
                let click = POINT { x: bounds.left + 10, y: bounds.top + 10 };
                assert_eq!(document::reply_copy_target(edit, click).map(|(_, index)| index), Some(action));
                assert!(matches!(&app.transcript_actions[action], document::Action::CopyReply(copied) if copied == expected));
                assert!(surface::copy_button(edit, click).is_some());
                let l = (click.x as isize & 0xffff) | (click.y as isize) << 16;
                SendMessageW(edit, WM_MOUSEMOVE, 0, l);
                SendMessageW(edit, WM_LBUTTONDOWN, 1, l);
                SendMessageW(edit, WM_LBUTTONUP, 0, l);
                assert_eq!(requested.take(), Some((action, edit)));
                if expected == body {
                    let branch_x = bounds.right + 12;
                    let branch_click = (branch_x as isize & 0xffff) | (click.y as isize) << 16;
                    assert!(matches!(&app.transcript_actions[action + 1], document::Action::BranchReply(turn) if turn == "completed-first"));
                    SendMessageW(edit, WM_MOUSEMOVE, 0, branch_click);
                    SendMessageW(edit, WM_LBUTTONDOWN, 1, branch_click);
                    SendMessageW(edit, WM_LBUTTONUP, 0, branch_click);
                    assert_eq!(requested.take(), Some((action + 1, edit)));
                }
            }
            let prompt = transcript_position(edit, "Follow-up question.");
            assert!(document::reply_copy_target(edit, prompt).is_none());
            DestroyWindow(window);
        }
    }

    #[test]
    fn short_prompt_bubbles_keep_tight_padding_with_a_working_copy_button() {
        unsafe {
            let window = make_resume_test_window();
            let mut app = App::new(window, Server::launch(0).unwrap());
            app.layout();
            ShowWindow(window, SW_SHOWNOACTIVATE);
            let edit = app.output;
            let dc = GetDC(edit);
            let memory = CreateCompatibleDC(dc);
            let mut client: RECT = zeroed();
            GetClientRect(edit, &mut client);
            let bitmap = CreateCompatibleBitmap(dc, client.right, client.bottom);
            let previous_bitmap = SelectObject(memory, bitmap);
            let dpi = windows_sys::Win32::UI::HiDpi::GetDpiForWindow(edit).max(96) as i32;
            let content = theme::font_sizes().0;
            let face = theme::general(|settings| settings.content_face.name());
            let font = app_font(
                face,
                ((content * 3).div_ceil(2) as i32 * dpi + 72) / 144,
                400,
            );
            let previous_font = SelectObject(dc, font);
            let mut height = None;
            for (body, prompt) in [
                ("i", "i"),
                ("ii", "ii"),
                ("iii", "iii"),
                ("i\r\n\r\n  \t\r\n", "i"),
                (
                    "[Z9](https://example.com/a-long-link-target-that-is-not-visible)",
                    "Z9",
                ),
            ] {
                app.history.update("short", "You", body, false);
                app.dirty = true;
                app.render();
                SendMessageW(edit, WM_PRINTCLIENT, memory as usize, PRF_CLIENT as isize);
                let start = transcript_position(edit, prompt);
                let inside = POINT {
                    x: start.x + 1,
                    y: start.y + 3,
                };
                let copy = surface::copy_button(edit, inside).expect("short prompt copy control");
                assert_eq!(
                    copy.bottom - start.y,
                    *height.get_or_insert(copy.bottom - start.y)
                );
                let text = wide(prompt);
                let mut size: SIZE = zeroed();
                assert_ne!(
                    GetTextExtentPoint32W(dc, text.as_ptr(), prompt.len() as i32, &mut size),
                    0
                );
                let padding = copy.right + document::PROMPT_COPY_INSET - start.x - size.cx;
                assert!(
                    (9..=23).contains(&padding),
                    "right padding for {prompt:?}: {padding}px"
                );
                let click = POINT {
                    x: (copy.left + copy.right) / 2,
                    y: (copy.top + copy.bottom) / 2,
                };
                assert_eq!(
                    surface::copy_target(edit, click).map(|(_, index)| index),
                    Some(0)
                );
                let bridge = POINT {
                    x: click.x,
                    y: copy.top - 1,
                };
                assert!(surface::copy_button(edit, bridge).is_some());
                assert_ne!(
                    GetPixel(memory, bridge.x, bridge.y),
                    theme::color(appearance::COMPOSER)
                );
                assert_eq!((copy.right - copy.left, copy.bottom - copy.top), (32, 26));
            }
            app.history
                .update("after", "Codex", "Following reply.", false);
            app.dirty = true;
            app.render();
            SendMessageW(edit, WM_PRINTCLIENT, memory as usize, PRF_CLIENT as isize);
            let prompt = transcript_position(edit, "Z9");
            let copy = surface::copy_button(
                edit,
                POINT {
                    x: prompt.x + 1,
                    y: prompt.y + 3,
                },
            )
            .unwrap();
            assert!(copy.bottom <= transcript_position(edit, "Following reply.").y);
            app.history
                .update("short", "You", "~~~rust\nlet sample = 42;\n~~~", false);
            app.dirty = true;
            app.render();
            SendMessageW(edit, WM_PRINTCLIENT, memory as usize, PRF_CLIENT as isize);
            let code = transcript_position(edit, "let sample");
            assert!(surface::copy_button(
                edit,
                POINT {
                    x: code.x + 1,
                    y: code.y + 3
                }
            )
            .is_none());
            SelectObject(dc, previous_font);
            DeleteObject(font);
            SelectObject(memory, previous_bitmap);
            DeleteObject(bitmap);
            DeleteDC(memory);
            ReleaseDC(edit, dc);
            DestroyWindow(window);
        }
    }

    #[test]
    fn transcript_shades_and_right_aligns_only_user_prompts() {
        unsafe {
            let w = CreateWindowExW(
                0,
                wide("STATIC").as_ptr(),
                wide("Prompt layout test").as_ptr(),
                WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
                0,
                0,
                1100,
                720,
                0,
                0,
                GetModuleHandleW(std::ptr::null()),
                std::ptr::null(),
            );
            let mut app = App::new(w, Server::launch(0).unwrap());
            app.layout();
            ShowWindow(w, SW_SHOWNOACTIVATE);
            app.history
                .update("reply", "Codex", "Plain assistant reply.", false);
            app.history.update(
                "prompt",
                "You",
                "Short human prompt.\nSecond prompt line.",
                false,
            );
            app.history
                .update("reply-2", "Codex", "Second unshaded reply.", false);
            app.render();

            let plain = text(app.output);
            assert!(
                plain.contains("Plain assistant reply.") && plain.contains("Short human prompt.")
            );
            assert!(!plain.contains("Codex") && !plain.contains("You"));
            let edit = app.output;
            let find = |line: &str| {
                use windows::{
                    core::PCWSTR,
                    Win32::UI::Controls::RichEdit::{CHARRANGE, EM_FINDTEXTEXW, FINDTEXTEXW},
                };
                let line = wide(line);
                let mut query = FINDTEXTEXW {
                    chrg: CHARRANGE {
                        cpMin: 0,
                        cpMax: -1,
                    },
                    lpstrText: PCWSTR(line.as_ptr()),
                    ..Default::default()
                };
                let index = SendMessageW(edit, EM_FINDTEXTEXW, 1, (&mut query as *mut _) as isize);
                assert!(index >= 0);
                index
            };
            let position = |index| {
                let mut pos: POINT = zeroed();
                SendMessageW(
                    edit,
                    EM_POSFROMCHAR,
                    (&mut pos as *mut POINT) as usize,
                    index,
                );
                pos
            };
            let first = position(find("Short human prompt."));
            let second = position(find("Second prompt line."));
            assert!(second.y > first.y);
            assert_eq!(
                second.x, first.x,
                "Prompt lines must share the same left padding"
            );
            assert_eq!(
                document::prompt_at(
                    edit,
                    POINT {
                        x: first.x + 12,
                        y: first.y + 3
                    }
                ),
                Some(0)
            );
            let edit_style = SendMessageW(edit, WM_USER + 205, 0, 0);
            assert_ne!(edit_style as usize & document::SES_HIDEGRIDLINES, 0);
            let check_bubble = |expected_right: Option<i32>| {
                let mut client: RECT = zeroed();
                let mut format: RECT = zeroed();
                GetClientRect(edit, &mut client);
                SendMessageW(edit, EM_GETRECT, 0, (&mut format as *mut RECT) as isize);
                let dc = GetDC(edit);
                let memory = CreateCompatibleDC(dc);
                let bitmap = CreateCompatibleBitmap(dc, client.right, client.bottom);
                let old = SelectObject(memory, bitmap);
                SendMessageW(edit, WM_PRINTCLIENT, memory as usize, PRF_CLIENT as isize);

                let fill = theme::color(appearance::COMPOSER);
                let canvas = theme::color(appearance::CANVAS);
                let first_line = position(find("Short human prompt.")).y;
                let last_line = position(find("Second prompt line.")).y;
                let top_limit = (first_line - 24).max(client.top);
                let bottom_limit = (last_line + 48).min(client.bottom);
                let covered: Vec<_> = (top_limit..bottom_limit)
                    .step_by(2)
                    .flat_map(|y| (format.left..format.right).step_by(2).map(move |x| (x, y)))
                    .filter(|&(x, y)| GetPixel(memory, x, y) == fill)
                    .collect();
                assert!(
                    !covered.is_empty(),
                    "No prompt background pixels were rendered"
                );
                let min = covered.iter().map(|&(x, _)| x).min().unwrap();
                let max = covered.iter().map(|&(x, _)| x).max().unwrap();
                let expected_right = expected_right.unwrap_or(format.right);
                let top = covered.iter().map(|&(_, y)| y).min().unwrap();
                let bottom = covered.iter().map(|&(_, y)| y).max().unwrap();
                assert!(bottom - top >= 35, "Prompt padding was not painted");
                assert!(
                    (min - 2..=max + 2).all(|x| GetPixel(memory, x, top - 1) != 0x00c0c0c0),
                    "Native table outline was painted"
                );
                assert!(
                    min > (format.left + format.right) / 2,
                    "Prompt starts at {min}, format column is {}..{}",
                    format.left,
                    format.right
                );
                assert!(
                    (max - expected_right).abs() < 12,
                    "Prompt ends at {max}, expected {}",
                    expected_right
                );
                assert_eq!(
                    GetPixel(memory, min, top),
                    canvas,
                    "Top corner should be rounded"
                );
                assert_eq!(
                    GetPixel(memory, max, bottom),
                    canvas,
                    "Bottom corner should be rounded"
                );
                assert_eq!(GetPixel(memory, format.left + 1, format.top + 30), canvas);
                SelectObject(memory, old);
                DeleteObject(bitmap);
                DeleteDC(memory);
                ReleaseDC(edit, dc);
            };
            check_bubble(None);
            let mut format: RECT = zeroed();
            SendMessageW(edit, EM_GETRECT, 0, (&mut format as *mut RECT) as isize);
            let mut wider = format;
            wider.right += 30;
            // The restored window can change its reading rectangle before the RTF is reflowed.
            SendMessageW(edit, EM_SETRECT, 0, (&wider as *const RECT) as isize);
            check_bubble(Some(format.right));
            SendMessageW(edit, EM_SETRECT, 0, (&format as *const RECT) as isize);
            check_bubble(None);
            let button = surface::copy_button(
                edit,
                POINT {
                    x: first.x + 12,
                    y: second.y + 3,
                },
            )
            .expect("The rendered prompt must have a copy button");
            let copy_point = POINT {
                x: (button.left + button.right) / 2,
                y: (button.top + button.bottom) / 2,
            };
            assert_eq!(document::prompt_at(edit, copy_point), Some(0));
            SetWindowPos(
                w,
                0,
                0,
                0,
                900,
                690,
                SWP_NOZORDER | SWP_NOMOVE | SWP_NOACTIVATE,
            );
            app.resize();
            check_bubble(None);
            ShowWindow(edit, SW_HIDE);
            app.layout();
            app.dirty = true;
            app.render();
            check_bubble(None);
            ShowWindow(edit, SW_SHOWNOACTIVATE);
            let long_prompt = format!("Wrapped prompt with {}", "extra words ".repeat(12));
            app.history.update("prompt", "You", &long_prompt, false);
            app.dirty = true;
            app.render();
            let index = find("Wrapped prompt");
            let first = position(index);
            let second = (index + 1..index + long_prompt.len() as isize)
                .map(position)
                .find(|point| point.y > first.y)
                .expect("The long prompt must visibly wrap");
            assert_eq!(
                second.x, first.x,
                "Wrapped lines must share the first line's padding"
            );
            app.history.update(
                "reply",
                "Codex",
                "| Project | Count |\n| --- | ---: |\n| Notes | 3 |",
                false,
            );
            app.dirty = true;
            app.render();
            let name = position(find("Project"));
            let count = position(find("Count"));
            let notes = position(find("Notes"));
            assert!(count.x > name.x && count.y == name.y && notes.y > name.y);
            app.history.update(
                "reply",
                "Codex",
                "| Seller | Bundle deal |\n|---|---|\n| [North Pier](https://example.com/store/north-pier/seasonal-offers) | Trial pack: **$3.60 for 18**, down from $8.10. Limited quantity. |\n| [West Point](https://example.org/catalog/clearance/assorted-bundles) | **Up to 20% off** selected bundles, including assorted starter kits and full packs from **$11.99**. |",
                false,
            );
            app.dirty = true;
            app.render();
            let seller = position(find("Seller"));
            let deal = position(find("Bundle deal"));
            assert!(deal.x > seller.x && deal.y == seller.y);
            assert!(text(edit).contains("$11.99"));
            let draft = |lines| {
                (1..=lines)
                    .map(|i| format!("Draft line {i}"))
                    .collect::<Vec<_>>()
                    .join("\r\n")
            };
            set(app.input, &draft(13));
            app.controls();
            let capped_height = app.composer_height;
            let mut visible: RECT = zeroed();
            SendMessageW(
                app.input,
                EM_GETRECT,
                0,
                (&mut visible as *mut RECT) as isize,
            );
            assert_eq!(SendMessageW(app.input, EM_GETFIRSTVISIBLELINE, 0, 0), 0);
            let line_height = app.composer_line_height();
            assert!((13 * line_height..14 * line_height).contains(&(visible.bottom - visible.top)));
            set(app.input, &draft(20));
            app.controls();
            assert_eq!(app.composer_height, capped_height);
            assert_ne!(
                GetWindowLongPtrW(app.input, GWL_STYLE) & WS_VSCROLL as isize,
                0
            );
            let end = GetWindowTextLengthW(app.input);
            SendMessageW(app.input, EM_SETSEL, end as usize, end as isize);
            SendMessageW(app.input, EM_SCROLLCARET, 0, 0);
            assert!(SendMessageW(app.input, EM_GETFIRSTVISIBLELINE, 0, 0) > 0);
            DestroyWindow(w);
        }
    }

    #[test]
    fn transcript_margin_clicks_do_not_select_text() {
        unsafe {
            let window = make_resume_test_window();
            let mut app = App::new(window, Server::launch(0).unwrap());
            app.layout();
            ShowWindow(window, SW_SHOWNOACTIVATE);
            app.history.update(
                "reply",
                "Codex",
                "Assistant output stays selectable.",
                false,
            );
            app.history.update("input", "You", "Short input", false);
            app.render();
            let edit = app.output;
            let mut format: RECT = zeroed();
            SendMessageW(edit, EM_GETRECT, 0, (&mut format as *mut RECT) as isize);
            let dc = GetDC(edit);
            let memory = CreateCompatibleDC(dc);
            let bitmap = CreateCompatibleBitmap(dc, format.right + 32, format.bottom + 32);
            let previous = SelectObject(memory, bitmap);
            SendMessageW(edit, WM_PRINTCLIENT, memory as usize, PRF_CLIENT as isize);
            let output = transcript_position(edit, "Assistant output");
            let input = transcript_position(edit, "Short input");
            let coords = |x: i32, y: i32| (x as isize & 0xffff) | (y as isize) << 16;
            let inset = POINT {
                x: input.x - 1,
                y: input.y + 6,
            };
            assert_eq!(
                GetPixel(memory, inset.x, inset.y),
                theme::color(appearance::COMPOSER)
            );
            for point in [
                coords(format.left - 2, output.y + 4),
                coords(format.left + 10, input.y + 4),
                coords(inset.x, inset.y),
            ] {
                SendMessageW(edit, EM_SETSEL, 0, -1);
                SendMessageW(edit, WM_LBUTTONDOWN, 1, point);
                SendMessageW(edit, WM_LBUTTONUP, 0, point);
                SendMessageW(edit, WM_LBUTTONDBLCLK, 1, point);
                SendMessageW(edit, WM_LBUTTONUP, 0, point);
                assert!(document::plain_selection(edit).is_none());
            }
            let word = coords(output.x + 14, output.y + 4);
            SendMessageW(edit, WM_LBUTTONDBLCLK, 1, word);
            assert_eq!(document::plain_selection(edit).unwrap().trim(), "Assistant");
            SendMessageW(edit, WM_LBUTTONUP, 0, word);
            let word = coords(input.x + 8, input.y + 4);
            SendMessageW(edit, WM_LBUTTONDBLCLK, 1, word);
            assert_eq!(document::plain_selection(edit).unwrap().trim(), "Short");
            SendMessageW(edit, WM_LBUTTONUP, 0, word);
            SelectObject(memory, previous);
            DeleteObject(bitmap);
            DeleteDC(memory);
            ReleaseDC(edit, dc);
            DestroyWindow(window);
        }
    }

    #[test]
    fn collapsing_sidebar_recenters_the_chat_and_remembers_the_layout() {
        unsafe {
            let window = make_resume_test_window();
            let mut app = App::new(window, Server::launch(0).unwrap());
            let file = paths::data_dir().unwrap().join(format!(
                "sidebar-test-{:?}.json",
                windows::Win32::System::Com::CoCreateGuid().unwrap()
            ));
            app.load_resume(file.clone());
            app.groups.closed[1] = false;
            app.rows = (0..32)
                .map(|i| (format!("chat-{i}"), format!("Example chat {i}")))
                .collect();
            app.cursor = Some("more-chats".into());
            app.rebuild_list();
            app.history
                .update("prompt", "You", "A prompt with a painted bubble.", false);
            app.layout();
            ShowWindow(window, SW_SHOWNOACTIVATE);
            app.render();
            let mut client: RECT = zeroed();
            GetClientRect(window, &mut client);
            let position = |handle| {
                let mut rect: RECT = zeroed();
                GetWindowRect(handle, &mut rect);
                MapWindowPoints(0, window, (&mut rect as *mut RECT).cast(), 2);
                rect
            };
            let mut fmt: RECT = zeroed();
            let toggle = app.btn(SIDEBAR_TOGGLE);
            let expanded_input = position(app.input);
            assert_eq!(text(toggle), "Collapse chat list");
            let collapse = position(toggle);
            assert_eq!(collapse.right, appearance::sidebar_width(client.right));
            assert!((collapse.top + collapse.bottom - client.bottom).abs() <= 1);
            let list = position(app.list);
            let overlap = POINT {
                x: collapse.left + 5,
                y: (collapse.top + collapse.bottom) / 2,
            };
            assert!(
                (list.left..list.right).contains(&overlap.x)
                    && (list.top..list.bottom).contains(&overlap.y)
            );
            assert_eq!(
                ChildWindowFromPointEx(window, overlap, CWP_SKIPINVISIBLE),
                toggle
            );
            app.action(SIDEBAR_TOGGLE, 0);
            let buffered = || GetWindowLongPtrW(window, GWL_EXSTYLE) & WS_EX_COMPOSITED as isize != 0;
            assert!(buffered());
            let begin = app
                .sidebar_motion
                .as_ref()
                .expect("sidebar should animate")
                .begin;
            app.animate_sidebar(begin + std::time::Duration::from_millis(SIDEBAR_MOTION_MS / 2));
            let midpoint = appearance::chat_sidebar_width(window, client.right);
            assert!((1..appearance::sidebar_width(client.right)).contains(&midpoint));
            assert!(position(app.input).left < expanded_input.left);
            assert_ne!(IsWindowVisible(app.btn(MORE)), 0);
            assert!(buffered());
            app.animate_sidebar(begin + std::time::Duration::from_millis(SIDEBAR_MOTION_MS));
            assert!(appearance::sidebar_collapsed(window));
            assert!(!buffered());
            assert_eq!(text(toggle), "Expand chat list");
            assert_eq!(IsWindowVisible(app.list), 0);
            assert_ne!(IsWindowVisible(app.btn(OPTIONS)), 0);
            let gear = position(app.btn(OPTIONS));
            assert_eq!((gear.left, gear.top), (10, client.bottom - 42));
            let input = position(app.input);
            let output = position(app.output);
            let expand = position(toggle);
            assert_eq!(expand.left, 0);
            assert_eq!(expand.right - expand.left, collapse.right - collapse.left);
            assert!((expand.top + expand.bottom - client.bottom).abs() <= 1);
            assert_eq!(
                ChildWindowFromPointEx(
                    window,
                    POINT {
                        x: 10,
                        y: client.bottom / 2
                    },
                    CWP_SKIPINVISIBLE
                ),
                toggle
            );
            assert_eq!(output.left, 0);
            assert!((input.left + input.right - client.right).abs() <= 1);
            assert!(input.left < expanded_input.left);
            SendMessageW(app.output, EM_GETRECT, 0, (&mut fmt as *mut RECT) as isize);
            assert_eq!(fmt.left, input.left + appearance::COLUMN_LEFT_PADDING);
            assert_eq!(position(app.status).left, fmt.left);
            app.save_resume().unwrap();
            assert!(resume::load(&file).sidebar_collapsed);
            app.action(SIDEBAR_TOGGLE, 0);
            let begin = app.sidebar_motion.as_ref().unwrap().begin;
            assert_eq!(IsWindowVisible(app.list), 0);
            assert_eq!(IsWindowVisible(app.btn(MORE)), 0);
            app.animate_sidebar(begin + std::time::Duration::from_millis(SIDEBAR_MOTION_MS / 2));
            assert_ne!(IsWindowVisible(app.list), 0);
            assert_ne!(IsWindowVisible(app.btn(MORE)), 0);
            assert!(buffered());
            app.animate_sidebar(begin + std::time::Duration::from_millis(SIDEBAR_MOTION_MS));
            assert!(!buffered());
            assert_ne!(IsWindowVisible(app.list), 0);
            let expanded = position(app.input);
            assert_eq!(
                (expanded.left, expanded.right),
                (expanded_input.left, expanded_input.right)
            );
            assert_eq!(text(toggle), "Collapse chat list");
            DestroyWindow(window);
            std::fs::remove_file(file).unwrap();
        }
    }

    #[test]
    fn prepending_history_preserves_the_visible_message_position() {
        unsafe {
            let window = make_resume_test_window();
            let mut app = App::new(window, Server::launch(0).unwrap());
            app.layout();
            ShowWindow(window, SW_SHOWNOACTIVATE);
            app.history.update(
                "recent",
                "Codex",
                &format!("Recent marker\n{}", "Current line\n".repeat(90)),
                false,
            );
            app.render();
            let output = app.output;
            SendMessageW(output, WM_VSCROLL, SB_TOP as usize, 0);
            let top = transcript_position(output, "Recent marker").y;
            let mut older = History {
                shown: 1,
                ..History::default()
            };
            older.update("older", "You", &"Older line\n".repeat(60), false);
            app.history.prepend(older);
            app.prepend_history = true;
            app.dirty = true;
            app.render();
            let restored = transcript_position(output, "Recent marker").y;
            assert!(
                (restored - top).abs() <= 1,
                "visible text moved from {top} to {restored}"
            );
            assert!(SendMessageW(output, EM_GETFIRSTVISIBLELINE, 0, 0) > 0);
            DestroyWindow(window);
        }
    }

    #[test]
    fn output_follows_bottom_and_preserves_scrolled_position() {
        unsafe {
            let w = CreateWindowExW(
                0,
                wide("STATIC").as_ptr(),
                wide("Scroll test").as_ptr(),
                WS_OVERLAPPED,
                0,
                0,
                950,
                700,
                0,
                0,
                GetModuleHandleW(std::ptr::null()),
                std::ptr::null(),
            );
            let mut app = App::new(w, Server::launch(0).unwrap());
            app.layout();
            app.history
                .update("msg", "Codex", &"line\n".repeat(150), false);
            app.render();
            ShowWindow(w, SW_SHOWNOACTIVATE);
            let shape = CreateRectRgn(0, 0, 0, 0);
            assert!(GetWindowRgn(app.btn(JUMP_LATEST), shape) != ERROR as i32);
            assert_eq!(PtInRegion(shape, 0, 0), 0);
            assert_ne!(PtInRegion(shape, 71, 15), 0);
            DeleteObject(shape);
            let output = app.output;
            let first = || SendMessageW(output, EM_GETFIRSTVISIBLELINE, 0, 0);
            // Exercise the narrow window and the wide-desktop width cap.
            for width in [790, 960, 1700] {
                SetWindowPos(
                    w,
                    0,
                    0,
                    0,
                    width,
                    720,
                    SWP_NOMOVE | SWP_NOACTIVATE | SWP_NOZORDER,
                );
                app.layout();
                let mut boxes = Vec::new();
                for hwnd in [app.output, app.input] {
                    let mut window: RECT = zeroed();
                    GetWindowRect(hwnd, &mut window);
                    let mut fmt: RECT = zeroed();
                    SendMessageW(hwnd, EM_GETRECT, 0, &mut fmt as *mut _ as isize);
                    boxes.push((
                        window.left,
                        window.right,
                        window.left + fmt.left,
                        window.left + fmt.right,
                    ));
                }
                assert_eq!(boxes[0].2, boxes[1].2, "caret alignment at {width}");
                assert_eq!(boxes[0].3, boxes[1].3, "column width at {width}");
                let mut client: RECT = zeroed();
                GetClientRect(w, &mut client);
                let side = appearance::sidebar_width(client.right);
                let dpi = windows_sys::Win32::UI::HiDpi::GetDpiForWindow(w).max(96) as i32;
                let baseline = (client.right - side - 50).min(936 * dpi / 96);
                let composer_width = boxes[1].1 - boxes[1].0 + 2;
                assert!((10 * composer_width - 9 * baseline).abs() <= 5);
                let bounds = |control| {
                    let mut rect: RECT = zeroed();
                    assert_ne!(GetWindowRect(control, &mut rect), 0);
                    rect
                };
                let heading = bounds(app.heading);
                let status = bounds(app.status);
                assert_eq!(heading.left + appearance::COLUMN_LEFT_PADDING, boxes[1].2);
                assert_eq!(bounds(app.title_edit).left, boxes[1].2);
                assert_eq!(status.left, boxes[1].2);
                assert_eq!(status.right, boxes[1].1 - 12);
                assert_eq!(bounds(app.btn(PLUS)).left, boxes[1].0 + 3);
                assert_eq!(bounds(app.btn(TURN_ACTION)).right, boxes[1].1 - 14);
                let mut far_right = POINT {
                    x: client.right,
                    y: 0,
                };
                ClientToScreen(w, &mut far_right);
                assert_eq!(
                    boxes[0].1, far_right.x,
                    "Scrollbar stays at the window's right edge"
                );
                assert!(
                    boxes[0].0 < boxes[1].0,
                    "The transcript starts at the sidebar edge"
                );
                let mut output_bounds: RECT = zeroed();
                GetWindowRect(output, &mut output_bounds);
                for x in [(boxes[0].0 + boxes[0].2) / 2, (boxes[0].1 + boxes[0].3) / 2] {
                    assert_eq!(
                        app.middle_scroll_target(POINT {
                            x,
                            y: output_bounds.top + 24
                        }),
                        Some(output)
                    );
                }
                let input_bounds = bounds(app.input);
                let composer_y = (input_bounds.top + input_bounds.bottom) / 2;
                for x in [(boxes[0].0 + boxes[0].2) / 2, (boxes[0].1 + boxes[0].3) / 2] {
                    assert_eq!(
                        app.middle_scroll_target(POINT { x, y: composer_y }),
                        Some(output)
                    );
                }
                assert_eq!(
                    app.middle_scroll_target(POINT {
                        x: (input_bounds.left + input_bounds.right) / 2,
                        y: composer_y,
                    }),
                    None
                );
            }
            app.scroll_to_end = true;
            app.dirty = true;
            app.render();
            let bottom = first();
            assert!(bottom > 100, "first visible line at open: {bottom}");
            SendMessageW(app.output, EM_LINESCROLL, 0, -40);
            let reading = first();
            app.history.update("msg", "Codex", "extra line\n", true);
            app.dirty = true;
            app.render();
            assert_eq!(
                SendMessageW(app.output, EM_GETFIRSTVISIBLELINE, 0, 0),
                reading
            );
            SendMessageW(output, WM_MOUSEWHEEL, 120 << 16, 0);
            app.history.update("msg", "Codex", "streamed line\n", true);
            app.dirty = true;
            app.render();
            assert!(surface::pause_for_render(output).is_some());
            app.diff_mode = true;
            app.live_diff = format!("{}{}", "line\n".repeat(150), "+long-".repeat(500));
            app.scroll_to_end = true;
            app.dirty = true;
            app.render();
            let getpos = || {
                let mut pos: POINT = zeroed();
                SendMessageW(
                    output,
                    document::GET_SCROLL_POS,
                    0,
                    &mut pos as *mut _ as isize,
                );
                pos
            };
            assert_eq!(
                getpos().x,
                0,
                "Long final lines must start at the left edge"
            );
            assert_eq!(
                GetWindowLongPtrW(output, GWL_STYLE) & WS_HSCROLL as isize,
                0
            );
            assert!(
                SendMessageW(output, EM_GETLINECOUNT, 0, 0) > 151,
                "Long diff line must wrap"
            );
            SendMessageW(output, WM_HSCROLL, SB_RIGHT as usize, 0);
            assert_eq!(getpos().x, 0);
            app.action(DIFF, 0);
            app.action(DIFF, 0);
            assert_eq!(getpos().x, 0);
            DestroyWindow(w);
        }
    }
    #[test]
    fn wallpaper_pixels_stay_fixed_while_visible_transcript_scrolls() {
        theme::enable_test_wallpaper();
        unsafe {
            let w = CreateWindowExW(
                0,
                wide("STATIC").as_ptr(),
                wide("Codex Lite rendering test").as_ptr(),
                WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
                0,
                0,
                1510,
                700,
                0,
                0,
                GetModuleHandleW(std::ptr::null()),
                std::ptr::null(),
            );
            let mut app = App::new(w, Server::launch(0).unwrap());
            app.layout();
            ShowWindow(w, SW_SHOWNOACTIVATE);
            let sample = |h: H| {
                let mut r: RECT = zeroed();
                GetClientRect(h, &mut r);
                let screen = GetDC(h);
                let dc = CreateCompatibleDC(screen);
                let bmp = CreateCompatibleBitmap(screen, r.right, r.bottom);
                let old = SelectObject(dc, bmp);
                SendMessageW(h, WM_PRINTCLIENT, dc as usize, PRF_CLIENT as isize);
                let mut pixels = Vec::new();
                // Left gutter is outside the text column and is all wallpaper.
                for x in [2, 4, 6, 8] {
                    for y in (5..r.bottom - 5).step_by(9) {
                        pixels.push(GetPixel(dc, x, y));
                    }
                }
                SelectObject(dc, old);
                DeleteObject(bmp);
                DeleteDC(dc);
                ReleaseDC(h, screen);
                pixels
            };
            let body = (0..180)
                .map(|n| format!("Line {n} in the conversation"))
                .collect::<Vec<_>>()
                .join("\n");
            app.history.update("sample", "Codex", &body, false);
            app.render();
            let start = SendMessageW(app.output, EM_GETFIRSTVISIBLELINE, 0, 0);
            let surface = SendMessageW(app.output, WM_APP + 72, 0, 0);
            assert_ne!(surface, 0);
            assert_ne!(surface, app.output);
            assert_eq!(
                SendMessageW(surface, WM_NCHITTEST, 0, 0),
                HTTRANSPARENT as isize
            );
            let before = sample(surface);
            assert!(
                before.iter().any(|p| *p != before[0]),
                "expected visible wallpaper detail"
            );
            SendMessageW(app.output, WM_VSCROLL, SB_PAGEUP as usize, 0);
            let up = SendMessageW(app.output, EM_GETFIRSTVISIBLELINE, 0, 0);
            assert!(up < start, "Page up must scroll the native text");
            assert_eq!(before, sample(surface), "Wallpaper moved during page up");
            SendMessageW(app.output, WM_VSCROLL, SB_PAGEDOWN as usize, 0);
            assert!(SendMessageW(app.output, EM_GETFIRSTVISIBLELINE, 0, 0) > up);
            assert_eq!(before, sample(surface), "Wallpaper moved during page down");
            DestroyWindow(w);
        }
    }
    fn wait(app: &mut App, done: impl Fn(&App) -> bool) {
        let until = Instant::now() + Duration::from_secs(120);
        while !done(app) {
            app.tick();
            assert!(Instant::now() < until, "Timed out: {}", text(app.status));
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    #[test]
    #[ignore = "reads catalog and usage from the signed-in app server"]
    fn signed_in_sidebar_and_picker() {
        unsafe {
            let w = CreateWindowExW(
                0,
                wide("STATIC").as_ptr(),
                std::ptr::null(),
                WS_OVERLAPPED,
                0,
                0,
                1000,
                700,
                0,
                0,
                GetModuleHandleW(std::ptr::null()),
                std::ptr::null(),
            );
            let mut app = App::new(w, Server::launch(0).unwrap());
            wait(&mut app, |a| {
                a.online
                    && !a.catalog.is_empty()
                    && !a.rows.is_empty()
                    && text(a.usage).contains('%')
            });
            assert!(!app.selected.is_empty());
            app.select(String::new());
            let params = app.turn_params();
            assert_eq!(params["model"], "gpt-6.2-sol");
            assert_eq!(params["effort"], "high");
            assert!(app.usage_tip.message().contains("(local time)"));
            assert!(text(app.btn(MODEL)).contains("High"));
            assert_eq!(order::item(app.list, 0), order::PINNED);
            assert!(!app.diff_mode);
            app.action(DIFF, 0);
            assert!(app.diff_mode);
            app.action(DIFF, 0);
            assert!(!app.diff_mode);
            println!("{}; {}", text(app.usage), app.usage_tip.message());
            DestroyWindow(w);
        }
    }
    #[test]
    #[ignore = "uses two signed-in app-server connections and harmless test messages"]
    fn live_writer_retry_after_release() {
        unsafe {
            let workspace = std::env::var("CODEX_LITE_TEST_DIR").expect("Set a scratch workspace");
            let w = CreateWindowExW(
                0,
                wide("STATIC").as_ptr(),
                wide("Writer recovery test").as_ptr(),
                WS_OVERLAPPED,
                0,
                0,
                960,
                700,
                0,
                0,
                GetModuleHandleW(std::ptr::null()),
                std::ptr::null(),
            );
            let mut app = App::new(w, Server::launch(0).unwrap());
            wait(&mut app, |app| app.online && !app.catalog.is_empty());
            app.action(NEW, 0);
            app.apply_workspace(&workspace);
            app.choice.effort = "low".into();
            set(
                app.input,
                "Reply with exactly READY. No tools or file changes.",
            );
            app.action(SEND, 0);
            wait(&mut app, |app| !app.busy);
            let id = app.selected.clone();
            assert!(
                !id.is_empty() && !app.resumed,
                "Lite did not release the idle chat"
            );
            wait(&mut app, |app| app.pending.is_empty());
            app.release_writers_when_idle();
            wait(&mut app, |app| app.online && !app.catalog.is_empty());

            fn rpc(server: &Server, request: u64, method: &str, params: Value) -> Value {
                server.send(json!({"id":request,"method":method,"params":params}));
                let deadline = Instant::now() + Duration::from_secs(15);
                loop {
                    let result = server
                        .events
                        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                        .unwrap()
                        .unwrap();
                    if result["id"].as_u64() == Some(request) {
                        return result;
                    }
                }
            }
            let other = Server::launch(0).unwrap();
            assert!(rpc(
                &other,
                1,
                "initialize",
                json!({"clientInfo":{"name":"lite_writer_fixture","version":"1"}})
            )["error"]
                .is_null());
            other.send(json!({"method":"initialized"}));
            let mut granted = false;
            for attempt in 2..16 {
                let reply = rpc(&other, attempt, "thread/resume", json!({"threadId":id}));
                if reply["error"].is_null() {
                    granted = true;
                    break;
                }
                assert!(
                    strv(&reply["error"], "message").contains("active writer"),
                    "{reply}"
                );
                std::thread::sleep(Duration::from_millis(300));
            }
            assert!(
                granted,
                "The other server could not acquire the released writer"
            );
            println!("A separate server acquired the test chat after Lite released it.");

            let draft = "Reply with exactly RETRIED. No tools or file changes.";
            set(app.input, draft);
            app.action(SEND, 0);
            wait(&mut app, |app| !app.starting_turn());
            assert!(
                app.writer_retry.is_some(),
                "The writer conflict did not enter retry"
            );
            assert_eq!(text(app.input), draft);
            println!("Lite preserved the draft while the other server held the writer.");
            let released = rpc(&other, 20, "thread/unsubscribe", json!({"threadId":id}));
            assert_eq!(released["result"]["status"], "unsubscribed", "{released}");
            drop(other);
            for _ in 0..12 {
                app.retry_writer();
                wait(&mut app, |app| !app.starting_turn());
                if app.writer_retry.is_none() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(350));
            }
            wait(&mut app, |app| !app.busy);
            let replies = app
                .history
                .messages
                .iter()
                .filter(|(_, role, body)| role == "Codex" && body.trim() == "RETRIED")
                .count();
            assert_eq!(replies, 1, "The deferred draft did not send exactly once");
            println!("Lite recovered and sent the draft exactly once after the other server released the writer.");
            assert!(rpc(
                &app.server,
                890_001,
                "thread/archive",
                json!({"threadId":id})
            )["error"]
                .is_null());
            DestroyWindow(w);
        }
    }

    #[test]
    #[ignore = "sends two real, read-only test prompts using the signed-in Codex account"]
    fn live_parallel_chats_and_switching() {
        unsafe {
            let w = CreateWindowExW(
                0,
                wide("STATIC").as_ptr(),
                wide("Parallel chat test").as_ptr(),
                WS_OVERLAPPED,
                0,
                0,
                960,
                700,
                0,
                0,
                GetModuleHandleW(std::ptr::null()),
                std::ptr::null(),
            );
            assert_ne!(w, 0);
            let mut app = App::new(w, Server::launch(0).unwrap());
            wait(&mut app, |app| app.online && !app.catalog.is_empty());
            let workspace = std::env::var("CODEX_LITE_TEST_DIR").expect("Set a scratch workspace");
            let start = |app: &mut App, prompt: &str| {
                app.action(NEW, 0);
                app.apply_workspace(&workspace);
                app.choice.effort = "low".into();
                set(app.input, prompt);
                app.action(SEND, 0);
                wait(app, |app| !app.starting_turn());
                assert!(app.busy, "Test turn did not start: {}", text(app.status));
                assert!(!app.live_turn.is_empty());
                app.selected.clone()
            };
            let a = start(
                &mut app,
                "QA thread A. Reply with a 650-word introductory explanation of how a water wheel works. Include the phrase WATER WHEEL TEST near the start. Answer in text only and do not use tools or edit files.",
            );
            println!("First chat accepted a real turn.");
            let b = start(
                &mut app,
                "QA thread B. Reply with a 650-word introductory explanation of how a sundial works. Include the phrase SUNDIAL TEST near the start. Answer in text only and do not use tools or edit files.",
            );
            assert_ne!(a, b);
            assert!(
                app.chat_running(&a) && app.chat_running(&b),
                "Both real turns did not overlap"
            );
            println!("Both chats have active turns.");

            let select_row = |app: &mut App, id: &str| {
                let target = app.rows.iter().position(|row| row.0 == id).unwrap() as isize;
                let count = SendMessageW(app.list, LB_GETCOUNT, 0, 0);
                let index = (0..count)
                    .find(|i| order::item(app.list, *i) == target)
                    .expect("Running chat is listed in the sidebar");
                SendMessageW(app.list, LB_SETCURSEL, index as usize, 0);
                app.action(LIST, LBN_SELCHANGE);
                assert_eq!(app.selected, id);
                assert!(app.busy, "The running state was lost when switching chats");
                assert!(text(app.status).starts_with("Working"));
            };
            select_row(&mut app, &a);
            select_row(&mut app, &b);
            select_row(&mut app, &a);
            assert!(app.chat_running(&a) && app.chat_running(&b));
            println!("Switched between the two active chats three times.");

            wait(&mut app, |app| {
                !app.chat_running(&a) && !app.chat_running(&b)
            });
            let has_reply = |app: &App, phrase: &str| {
                app.history
                    .messages
                    .iter()
                    .any(|(_, role, body)| role == "Codex" && body.contains(phrase))
            };
            assert!(has_reply(&app, "WATER WHEEL TEST"));
            app.select(b.clone());
            wait(&mut app, |app| !app.loading);
            assert!(has_reply(&app, "SUNDIAL TEST"));
            println!("Both real replies completed and appeared in their own chats.");

            for (request, id) in [(900_001, &a), (900_002, &b)] {
                app.server
                    .send(json!({"id":request,"method":"thread/archive","params":{"threadId":id}}));
                let deadline = Instant::now() + Duration::from_secs(12);
                loop {
                    let result = app
                        .server
                        .events
                        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                        .unwrap()
                        .unwrap();
                    if result["id"].as_u64() == Some(request) {
                        assert!(result["error"].is_null(), "Could not archive the test chat");
                        break;
                    }
                }
            }
            println!("Archived the two test chats.");
            DestroyWindow(w);
        }
    }

    #[test]
    #[ignore = "uses the owner's signed-in Codex app server and one model turn"]
    fn live_chat_and_diff() {
        unsafe {
            let w = CreateWindowExW(
                0,
                wide("STATIC").as_ptr(),
                wide("test").as_ptr(),
                WS_OVERLAPPED,
                0,
                0,
                900,
                700,
                0,
                0,
                GetModuleHandleW(std::ptr::null()),
                std::ptr::null(),
            );
            assert_ne!(w, 0);
            let mut a = App::new(w, Server::launch(0).unwrap());
            wait(&mut a, |a| {
                a.online && !a.rows.is_empty() && !a.catalog.is_empty()
            });
            let n = a.rows.len();
            a.select(a.rows.last().unwrap().0.clone());
            wait(&mut a, |a| !a.loading);
            assert!(!a.history.messages.is_empty());
            println!("Signed in. Loaded {n} chats and read existing history.");
            a.select(String::new());
            let workspace = std::env::var("CODEX_LITE_TEST_DIR").unwrap();
            a.apply_workspace(&workspace);
            let index = a.catalog.iter().position(|m| m.default_model).unwrap();
            let expected_model = a.catalog[index].key.clone();
            assert_eq!(a.turn_params()["model"], "gpt-6.2-sol");
            assert_eq!(a.turn_params()["effort"], "high");
            a.choose_model(index);
            let strength = a.catalog[index]
                .efforts
                .iter()
                .position(|s| s == "medium")
                .unwrap();
            a.choice.effort = a.catalog[index].efforts[strength].clone();
            a.save_picker();
            assert_eq!(a.turn_params()["model"], expected_model);
            assert_eq!(a.turn_params()["effort"], "medium");

            set(a.input,"Client smoke test. Use apply_patch to create native-check.txt in the current workspace containing just READY. Then reply READY.");
            a.action(SEND, 0);
            wait(&mut a, |a| !a.busy);
            let id = a.selected.clone();
            let reply_ok = a
                .history
                .messages
                .iter()
                .any(|(_, role, s)| role == "Codex" && s.contains("READY"));
            let user_ok = a.history.messages.iter().any(|(_, role, _)| role == "You");
            a.action(DIFF, 0);
            let diff_ok =
                text(a.output).contains("native-check.txt") && text(a.output).contains("+READY");
            let result = text(a.status);
            let saved = Choice::load(&id);
            assert_eq!(
                saved,
                Some(Choice {
                    model: expected_model.clone(),
                    effort: "medium".into()
                })
            );
            a.select(String::new());
            wait(&mut a, |app| {
                !app.pending.values().any(|p| matches!(p, Pending::Release))
            });
            assert!(a.drafts.is_empty());
            assert_eq!(a.choice, Choice::new_chat());
            a.select(id.clone());
            wait(&mut a, |app| !app.loading);
            assert_eq!(a.choice, saved.unwrap());
            assert_eq!(a.inherited.model, expected_model);
            assert_eq!(a.inherited.effort, "medium");
            println!("Verified model and reasoning effort on the completed server thread and after switching chats.");

            if !id.is_empty() {
                a.server
                    .send(json!({"id":987654,"method":"thread/archive","params":{"threadId":id}}));
                let until = Instant::now() + Duration::from_secs(15);
                loop {
                    let ev = a
                        .server
                        .events
                        .recv_timeout(until.saturating_duration_since(Instant::now()))
                        .unwrap()
                        .unwrap();
                    if ev["id"].as_u64() == Some(987654) {
                        assert!(ev["error"].is_null(), "Archive failed");
                        break;
                    }
                }
            }
            DestroyWindow(w);
            assert!(
                reply_ok && user_ok && diff_ok,
                "Live result: {result}. Reply={reply_ok} User={user_ok} Diff={diff_ok}"
            );
        }
    }
}
