use super::*;
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::mpsc::{self, Receiver},
    time::{SystemTime, UNIX_EPOCH},
};

pub const COMMAND: u32 = WM_APP + 88;
pub const OPEN: usize = 1;
pub const UPDATE: usize = 2;
pub unsafe fn refresh_sign_in(pane: H) {
    let button = GetDlgItem(pane, SIGN_IN);
    let connected = usage_web::signed_in(GetDlgItem(pane, BROWSER));
    set(
        button,
        if connected {
            "Signed in"
        } else {
            "Sign in to ChatGPT"
        },
    );
    EnableWindow(button, (!connected) as i32);
}

const LOCAL_READY: usize = 3;
pub const SET_GROUP: usize = 4;
pub const OPEN_OFFICIAL: usize = 5;
pub const REFRESH: i32 = 2291;
pub const PANEL: i32 = 2292;
pub const FILTER: i32 = 2293;
pub const RANGE: i32 = 2294;
pub const WEB: i32 = 2295;
pub const REDEEM: i32 = 2296;
pub const HISTORY: i32 = 2310;
pub const GROUP: i32 = 2311;
pub const BROWSER: i32 = 2312;
pub const SIGN_IN: i32 = 2313;
pub const PREVIEW_LIMIT: i32 = 2314;
pub const GROUPS: [&str; 6] = [
    "Daily activity",
    "Weekly activity",
    "Cumulative tokens",
    "By model",
    "By effort",
    "By speed",
];
pub const RANGES: [&str; 4] = [
    "Last 7 days",
    "Last 30 days",
    "Last 90 days",
    "All available history",
];
#[derive(Clone, Copy)]
pub enum Request {
    Limits,
    History,
    LocalThreads,
    Reset,
}

struct Line {
    text: String,
    percent: Option<u8>,
}
impl Line {
    fn plain(text: String) -> Self {
        Self {
            text,
            percent: None,
        }
    }
    fn progress(text: String, value: f64) -> Self {
        Self {
            text,
            percent: Some(value.clamp(0.0, 100.0).round() as u8),
        }
    }
}

#[derive(Default)]
pub struct Page {
    pane: H,
    range: usize,
    history_view: bool,
    native_view: bool,
    group: usize,
    local: Option<usage_history::LocalHistory>,
    local_rx: Option<Receiver<usage_history::LocalHistory>>,
    limits: Vec<Line>,
    summary: Vec<String>,
    history: Vec<(String, u64)>,
    credits: Vec<String>,
    reset_options: Vec<(String, String)>,
}

fn count(value: u64) -> String {
    let digits = value.to_string();
    let mut formatted = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            formatted.push(',');
        }
        formatted.push(digit);
    }
    formatted
}

pub fn utc_day(date: &str) -> Option<i64> {
    let mut parts = date.split('-').map(str::parse::<i64>);
    let year = parts.next()?.ok()?;
    let month = parts.next()?.ok()?;
    let day = parts.next()?.ok()?;
    if !(1970..=9999).contains(&year)
        || !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || parts.next().is_some()
    {
        return None;
    }
    // Convert Gregorian YYYY-MM-DD to the same day index as Unix UTC time.
    let previous = year - 1;
    let leap = previous / 4 - previous / 100 + previous / 400;
    let after_february = if month > 2 {
        if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) {
            1
        } else {
            2
        }
    } else {
        0
    };
    Some(year * 365 + leap + (367 * month - 362) / 12 + day - after_february - 719528)
}

fn reset_time(value: &Value) -> String {
    value.as_i64().map_or_else(String::new, |timestamp| {
        let label = footer::reset_text(Some(timestamp));
        label
            .strip_prefix("Weekly usage ")
            .map_or_else(String::new, |label| format!("\n{label}"))
    })
}

impl Page {
    fn limits(&mut self, response: &Value) {
        self.limits.clear();
        self.credits.clear();
        self.reset_options.clear();
        let buckets = response["rateLimitsByLimitId"].as_object();
        let legacy = &response["rateLimits"];
        let mut data: Vec<_> = buckets
            .into_iter()
            .flat_map(|items| {
                items
                    .iter()
                    .take(40)
                    .map(|(key, value)| (key.as_str(), value))
            })
            .collect();
        if data.is_empty() && legacy.is_object() {
            data.push((legacy["limitId"].as_str().unwrap_or("codex"), legacy));
        }
        for (id, bucket) in data {
            let name = bucket["limitName"]
                .as_str()
                .filter(|name| !name.is_empty())
                .unwrap_or(if id == "codex" { "Codex" } else { id });
            for slot in ["primary", "secondary"] {
                let window = &bucket[slot];
                let Some(used) = window["usedPercent"].as_f64() else {
                    continue;
                };
                let left = 100.0 - used.clamp(0.0, 100.0);
                let hours = window["windowDurationMins"].as_u64();
                let period = match hours {
                    Some(300) => "5-hour limit".into(),
                    Some(10080) => "Weekly limit".into(),
                    Some(minutes) if minutes % 60 == 0 => format!("{}-hour limit", minutes / 60),
                    Some(minutes) => format!("{minutes}-minute limit"),
                    None => format!("{slot} limit"),
                };
                self.limits.push(Line::progress(
                    format!(
                        "{name} · {period} · {left:.0}% left{}",
                        reset_time(&window["resetsAt"])
                    ),
                    left,
                ));
            }
            let individual = &bucket["individualLimit"];
            if let Some(remaining) = individual["remainingPercent"].as_f64() {
                self.limits.push(Line::progress(
                    format!(
                        "{name} · Individual limit · {remaining:.0}% left{}",
                        reset_time(&individual["resetsAt"])
                    ),
                    remaining,
                ));
            }
            if bucket["spendControlReached"] == true {
                self.limits
                    .push(Line::plain(format!("{name} · Spending limit reached")));
            }
            let credits = &bucket["credits"];
            if credits["unlimited"] == true {
                self.credits.push(format!("{name} · Unlimited credits"));
            } else if let Some(balance) = credits["balance"].as_str() {
                self.credits
                    .push(format!("{name} · Credit balance {balance}"));
            } else if let Some(available) = credits["hasCredits"].as_bool() {
                self.credits.push(format!(
                    "{name} · {}",
                    if available {
                        "Credits available"
                    } else {
                        "No extra credits"
                    }
                ));
            }
        }
        let resets = &response["rateLimitResetCredits"];
        if let Some(available) = resets["availableCount"].as_u64() {
            self.credits
                .push(format!("Available usage resets: {available}"));
            for credit in entries(&resets["credits"]).take(100) {
                let title = credit["title"]
                    .as_str()
                    .filter(|title| !title.is_empty())
                    .unwrap_or("Usage reset");
                let ends = credit["expiresAt"]
                    .as_i64()
                    .and_then(footer::date)
                    .map_or_else(String::new, |date| format!(" · expires {date}"));
                let status = credit["status"].as_str().unwrap_or("unknown");
                self.credits.push(format!("{title} · {status}{ends}"));
                if status == "available" {
                    if let Some(id) = credit["id"].as_str().filter(|id| !id.is_empty()) {
                        let expiry = if ends.is_empty() {
                            " · No expiration date"
                        } else {
                            &ends
                        };
                        self.reset_options
                            .push((id.into(), format!("{title}{expiry}")));
                    }
                }
            }
        }
    }

    fn history(&mut self, v: &Value) {
        self.summary.clear();
        for (key, title) in [
            ("lifetimeTokens", "Lifetime tokens"),
            ("peakDailyTokens", "Peak daily tokens"),
            ("currentStreakDays", "Current streak (days)"),
            ("longestStreakDays", "Longest streak (days)"),
            ("longestRunningTurnSec", "Longest turn (seconds)"),
        ] {
            if let Some(value) = v["summary"][key].as_u64() {
                self.summary.push(format!("{title}: {}", count(value)));
            }
        }
        self.history = entries(&v["dailyUsageBuckets"])
            .filter_map(|day| {
                Some((
                    day["startDate"].as_str()?.chars().take(10).collect(),
                    day["tokens"].as_u64()?,
                ))
            })
            .collect();
        self.history.sort_unstable_by(|a, b| b.0.cmp(&a.0));
        self.history.truncate(366);
    }

    fn recent(&self, days: i64) -> Vec<(i64, u64)> {
        let end = today();
        let first = self.history.last().and_then(|(date, _)| utc_day(date));
        let Some(first) = first else {
            return Vec::new();
        };
        let start = (end - days + 1).max(first);
        if start > end {
            return Vec::new();
        }
        let data: BTreeMap<_, _> = self
            .history
            .iter()
            .filter_map(|(date, tokens)| Some((utc_day(date)?, *tokens)))
            .collect();
        (start..=end)
            .map(|day| (day, data.get(&day).copied().unwrap_or(0)))
            .collect()
    }

    fn groups(&self, query: &str, days: i64) -> Vec<(String, u64)> {
        let Some(local) = self.local.as_ref() else {
            return Vec::new();
        };
        let mut counts = BTreeMap::<&str, u64>::new();
        let start = today() - days + 1;
        for (day, group, tokens) in &local.buckets {
            let label = &group[self.group.saturating_sub(3).min(2)];
            if *day >= start && (query.is_empty() || label.to_lowercase().contains(query)) {
                let total = counts.entry(label).or_default();
                *total = total.saturating_add(*tokens);
            }
        }
        let mut groups: Vec<_> = counts
            .into_iter()
            .map(|(title, tokens)| (title.to_owned(), tokens))
            .collect();
        groups.sort_by(|(a, x), (b, y)| y.cmp(x).then_with(|| a.cmp(b)));
        groups
    }

    unsafe fn render(&self) {
        let get = |id| GetDlgItem(self.pane, id);
        let web = usage_web::active(get(BROWSER));
        for id in [FILTER, GROUP, RANGE] {
            ShowWindow(
                get(id),
                if self.history_view && !web {
                    SW_SHOWNA
                } else {
                    SW_HIDE
                },
            );
        }
        ShowWindow(get(BROWSER), if web { SW_SHOWNA } else { SW_HIDE });
        ShowWindow(get(HISTORY), if web { SW_HIDE } else { SW_SHOWNA });
        ShowWindow(get(SIGN_IN), if web { SW_SHOWNA } else { SW_HIDE });
        refresh_sign_in(self.pane);
        ShowWindow(get(PANEL), if web { SW_HIDE } else { SW_SHOWNA });
        ShowWindow(get(REDEEM), SW_SHOWNA);
        EnableWindow(get(REDEEM), (!self.reset_options.is_empty()) as i32);
        set(get(WEB), if web { "Native usage" } else { "OpenAI usage" });
        let label = if self.history_view {
            let group = GROUPS[self.group.min(GROUPS.len() - 1)];
            if let Some(data) = self.local.as_ref().filter(|_| self.group >= 3) {
                format!("{group} · {} recent local chats", data.read_chats)
            } else {
                group.into()
            }
        } else {
            "Plan limits, credits, and token activity".into()
        };
        set(get(PANEL), &label);
        set(
            get(HISTORY),
            if self.history_view || web {
                "Back"
            } else {
                "Usage history"
            },
        );
        options::layout_usage(self.pane);
        InvalidateRect(get(PANEL), std::ptr::null(), 0);
    }
}

fn today() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
        / 86400
}

fn day_label(day: i64) -> String {
    let ticks = (day * 86400 + 11644473600) as u64 * 10000000;
    let file = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut utc: SYSTEMTIME = unsafe { zeroed() };
    if unsafe { windows_sys::Win32::System::Time::FileTimeToSystemTime(&file, &mut utc) } == 0 {
        return String::new();
    }
    format!("{:04}-{:02}-{:02}", utc.wYear, utc.wMonth, utc.wDay)
}

#[path = "usage_dashboard.rs"]
mod dashboard;
pub use dashboard::draw;

impl App {
    pub unsafe fn usage_command(&mut self, command: usize, value: isize) {
        let Some((pane, ..)) = self.settings.as_ref() else {
            return;
        };
        let pane = *pane;
        if command == LOCAL_READY {
            if let Some(page) = self.usage_page.as_mut() {
                if let Some(data) = page
                    .local_rx
                    .as_ref()
                    .and_then(|receive| receive.try_recv().ok())
                {
                    page.local = Some(data);
                    page.local_rx = None;
                    if IsWindowVisible(GetDlgItem(pane, PANEL)) != 0 {
                        page.render();
                    }
                }
            }
            return;
        }
        if IsWindowVisible(GetDlgItem(pane, WEB)) == 0 {
            return;
        }
        if command == PREVIEW_LIMIT as usize {
            PostMessageW(self.w, USAGE_LIMIT_NOTICE, 1, 0);
            return;
        }
        let browser = GetDlgItem(pane, BROWSER);
        if command == SIGN_IN as usize && usage_web::active(browser) {
            usage_web::sign_in(browser);
            return;
        }
        if command == REFRESH as usize && usage_web::active(browser) {
            usage_web::refresh(browser);
            self.refresh_limits();
            self.request_usage(pane);
            return;
        }
        let created = self.usage_page.is_none();
        let page = self.usage_page.get_or_insert_with(|| {
            Box::new(Page {
                pane,
                range: 1,
                ..Page::default()
            })
        });
        match command {
            OPEN | OPEN_OFFICIAL => {
                if command == OPEN_OFFICIAL {
                    page.native_view = false;
                }
                if !page.native_view && !usage_web::active(browser) {
                    ShowWindow(browser, SW_SHOWNA);
                    usage_web::open(browser);
                }
            }
            UPDATE if value >= 0 => page.range = (value as usize).min(3),
            UPDATE => {}
            SET_GROUP => page.group = (value.max(0) as usize).min(GROUPS.len() - 1),
            n if n == HISTORY as usize => {
                if usage_web::active(browser) {
                    usage_web::close();
                    page.history_view = false;
                } else {
                    page.history_view = !page.history_view;
                }
            }
            n if n == WEB as usize => {
                page.native_view = usage_web::active(browser);
                if page.native_view {
                    usage_web::close();
                    page.history_view = false;
                } else {
                    ShowWindow(browser, SW_SHOWNA);
                    usage_web::open(browser);
                }
            }
            n if n == REFRESH as usize => {
                page.local = None;
            }
            n if n == REDEEM as usize => {
                self.choose_reset(pane);
                return;
            }
            _ => return,
        }
        page.render();
        let local_view = page.history_view && page.group >= 3 && !usage_web::active(browser);
        if created || command == REFRESH as usize {
            self.request_usage(pane);
        }
        if local_view {
            self.local_usage(pane);
        }
    }

    fn request_usage(&mut self, pane: H) {
        if !self.online
            || self
                .pending
                .values()
                .any(|p| matches!(p, Pending::Usage(h, Request::History) if *h == pane))
        {
            return;
        }
        self.req(
            Pending::Usage(pane, Request::Limits),
            "account/rateLimits/read",
            json!({}),
        );
        self.req(
            Pending::Usage(pane, Request::History),
            "account/usage/read",
            json!({}),
        );
    }

    fn local_usage(&mut self, pane: H) {
        if !self.online
            || self
                .usage_page
                .as_ref()
                .is_none_or(|page| page.local.is_some() || page.local_rx.is_some())
            || self
                .pending
                .values()
                .any(|p| matches!(p, Pending::Usage(h, Request::LocalThreads) if *h == pane))
        {
            return;
        }
        self.req(Pending::Usage(pane, Request::LocalThreads), "thread/list",
            json!({"currentAccountOnly":true,"limit":24,"useStateDbOnly":true,"modelProviders":[],"sortKey":"updated_at"}));
    }

    pub fn usage_on_connect(&mut self) {
        if let Some(page) = self.usage_page.as_ref() {
            let (pane, local) = (page.pane, page.history_view && page.group >= 3);
            self.request_usage(pane);
            if local {
                self.local_usage(pane);
            }
        }
    }

    pub unsafe fn usage_reply(&mut self, pane: H, request: Request, response: &Value) {
        if matches!(request, Request::Reset) {
            let error = response["error"]["message"].as_str();
            let outcome = strv(&response["result"], "outcome");
            if response["error"].is_null() && matches!(outcome, "reset" | "alreadyRedeemed") {
                self.reset_usage_meter();
            }
            let message = error.unwrap_or(match outcome {
                "reset" | "alreadyRedeemed" => "Usage reset applied.",
                "nothingToReset" => "No usage window is eligible for a reset.",
                "noCredit" => "No reset credits are available.",
                _ => "The usage reset could not be confirmed.",
            });
            let owner = if IsWindow(pane) != 0 { pane } else { self.w };
            form::message(
                owner,
                message,
                "Usage resets",
                MB_OK,
            );
            self.request_usage(pane);
            return;
        }
        let Some(page) = self.usage_page.as_mut().filter(|page| page.pane == pane) else {
            return;
        };
        let result = &response["result"];
        let failed = response["error"]["message"]
            .as_str()
            .map(|_| "Usage data is unavailable. Try Refresh.");
        match request {
            Request::Limits => {
                page.limits(result);
                if let Some(message) = failed {
                    page.limits.push(Line::plain(message.into()));
                }
            }
            Request::History => {
                page.history(result);
                if let Some(message) = failed {
                    page.summary.push(message.into());
                }
            }
            Request::LocalThreads => {
                let paths: Vec<_> = entries(&result["data"])
                    .filter_map(|row| row["path"].as_str().map(PathBuf::from))
                    .take(24)
                    .collect();
                let (send, receive) = mpsc::sync_channel(1);
                page.local_rx = Some(receive);
                let window = self.w;
                std::thread::spawn(move || {
                    if send.send(usage_history::read(paths)).is_ok() {
                        PostMessageW(window, COMMAND, LOCAL_READY, 0);
                    }
                });
            }
            Request::Reset => unreachable!(),
        }
        if IsWindowVisible(GetDlgItem(pane, PANEL)) != 0 {
            page.render();
        }
    }

    unsafe fn choose_reset(&mut self, pane: H) {
        if self
            .pending
            .values()
            .any(|p| matches!(p, Pending::Usage(_, Request::Reset)))
        {
            return;
        }
        let Some(page) = self.usage_page.as_ref() else {
            return;
        };
        let (id, title) = match page.reset_options.as_slice() {
            [] => return,
            [credit] => credit,
            credits => {
                let owner = GetDlgItem(pane, REDEEM);
                let selected = chatmenu::themed_popup(pane, owner, 0, |menu| {
                    for (i, (_, title)) in credits.iter().enumerate() {
                        chatmenu::add_row(menu, i + 1, title, "", false, 0);
                    }
                });
                let Some(credit) = selected.checked_sub(1).and_then(|index| credits.get(index))
                else {
                    return;
                };
                credit
            }
        };
        let question = format!("Use this reset credit now?\r\n{title}");
        if !form::confirm(pane, &question, "Use reset") {
            return;
        }
        if let Ok(guid) = windows::Win32::System::Com::CoCreateGuid() {
            self.req(
                Pending::Usage(pane, Request::Reset),
                "account/rateLimitResetCredit/consume",
                json!({"creditId":id,"idempotencyKey":format!("{guid:?}")}),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reset_choices_include_expiration_without_redeeming() {
        let mut page = Page::default();
        page.limits(&json!({
            "rateLimitResetCredits": {"availableCount":1,
                "credits":[{"id":"test-reset","status":"available","title":"Weekly reset","expiresAt":1795003200}]}
        }));
        assert_eq!(page.reset_options.len(), 1);
        assert!(page.reset_options[0]
            .1
            .starts_with("Weekly reset · expires 2026-"));
    }

    #[test]
    fn history_dates_use_utc_days() {
        assert_eq!(utc_day("1970-01-01"), Some(0));
        assert_eq!(
            utc_day("2024-03-01").unwrap() - utc_day("2024-02-28").unwrap(),
            2
        );
        assert_eq!(
            utc_day("2025-03-01").unwrap() - utc_day("2025-02-28").unwrap(),
            1
        );
    }
}
