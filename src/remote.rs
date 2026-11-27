//! Host controls for the official Codex app-server relay.
use super::*;
use std::time::{SystemTime, UNIX_EPOCH};
use std::{fs, io, sync::OnceLock};

pub const COMMAND: u32 = WM_APP + 85;
pub const PAIR_TIMER: usize = 0x5250;
pub const STATUS: i32 = 2270;
pub const DETAIL: i32 = 2271;
pub const REFRESH: usize = 2272;
pub const TOGGLE: usize = 2273;
pub const PAIR: usize = 2274;
pub const DEVICES: usize = 2275;
pub const OTHER: usize = 2276;
pub const SSH: usize = 2277;
pub const KEEP_AWAKE: usize = 2278;
pub const QR: i32 = 2279;
pub(super) const PAIRING_CONFLICT_HELP: &str =
    "If official Codex is hosting Remote on this PC, turn it off there. Lite will retry using the existing pairing.";

pub(super) fn host_window() -> bool {
    static HOST: OnceLock<bool> = OnceLock::new();
    *HOST.get_or_init(|| {
        !cfg!(test) && !std::env::args_os().any(|arg| arg == "--thread" || arg == "--scheduled")
    })
}

pub fn client_name() -> &'static str {
    if host_window() {
        "codex_lite"
    } else {
        "codex_lite_aux"
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Request {
    Status,
    Enable,
    Disable,
    Pair,
    CheckPair,
    Devices,
    InspectDevices,
    Revoke,
}

impl Request {
    fn method(self) -> &'static str {
        match self {
            Self::Status => "remoteControl/status/read",
            Self::Enable => "remoteControl/enable",
            Self::Disable => "remoteControl/disable",
            Self::Pair => "remoteControl/pairing/start",
            Self::CheckPair => "remoteControl/pairing/status",
            Self::Devices | Self::InspectDevices => "remoteControl/client/list",
            Self::Revoke => "remoteControl/client/revoke",
        }
    }
}

#[derive(Default)]
enum Status {
    #[default]
    Unknown,
    Disabled,
    Connecting,
    Connected,
    Errored,
    Unsupported,
}
impl Status {
    fn label(&self) -> &'static str {
        match self {
            Self::Unknown => "Checking Remote availability…",
            Self::Disabled => "Remote access is off",
            Self::Connecting => "Connecting to Codex Remote…",
            Self::Connected => "Remote access is connected",
            Self::Errored => "Remote access could not connect",
            Self::Unsupported => "Remote access is unavailable in this backend",
        }
    }
    fn enabled(&self) -> bool {
        matches!(self, Self::Connecting | Self::Connected | Self::Errored)
    }
}
struct Pairing {
    token: String,
    code: Option<String>,
    expires: u64,
    qr: Option<qrcode::QrCode>,
}
impl Pairing {
    fn read(value: &Value) -> Option<Self> {
        let token = value["pairingCode"].as_str().filter(|s| !s.is_empty())?;
        let code = value["manualPairingCode"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let qr = make_pairing_qr(token);
        if code.is_none() && qr.is_none() {
            return None;
        }
        Some(Self {
            token: token.into(),
            code,
            expires: value["expiresAt"].as_u64()?,
            qr,
        })
    }
    fn expired(&self) -> bool {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .is_ok_and(|now| now.as_secs() >= self.expires)
    }
}
#[derive(Default)]
pub struct State {
    status: Status,
    environment: Option<String>,
    pairing: Option<Pairing>,
    paired: bool,
    revoking: Option<String>,
    detail: String,
    keep_awake: bool,
}
impl State {
    pub fn holds_connection(&self) -> bool {
        self.status.enabled()
    }

    pub fn keeps_awake(&self) -> bool {
        self.keep_awake && self.status.enabled()
    }
    fn ready(&self) -> bool {
        matches!(self.status, Status::Connected) && self.environment.is_some()
    }
    fn status(&mut self, result: &Value) {
        self.status = match strv(result, "status") {
            "disabled" => Status::Disabled,
            "connecting" => Status::Connecting,
            "connected" => Status::Connected,
            "errored" => Status::Errored,
            _ => Status::Unsupported,
        };
        let environment = result["environmentId"].as_str().filter(|id| !id.is_empty());
        if self.environment.as_deref() != environment {
            self.paired = false;
            self.revoking = None;
            self.detail.clear();
        }
        if self.environment.as_deref() != environment || !matches!(self.status, Status::Connected) {
            self.pairing = None;
        }
        self.environment = environment.map(str::to_owned);
    }
}

fn make_pairing_qr(token: &str) -> Option<qrcode::QrCode> {
    use std::fmt::Write;
    let mut url = String::from("https://chatgpt.com/codex/pair?pairing_code=");
    for byte in token.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            url.push(char::from(byte));
        } else {
            let _ = write!(url, "%{byte:02X}");
        }
    }
    qrcode::QrCode::with_error_correction_level(url.as_bytes(), qrcode::EcLevel::L).ok()
}

#[derive(Clone)]
struct Symbol {
    width: usize,
    dark: Vec<qrcode::Color>,
}

fn device_profiles(path: &Path) -> io::Result<serde_json::Map<String, Value>> {
    match fs::read(path) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(serde_json::Map::new()),
        Err(error) => Err(error),
    }
}

fn edit_device_profile(environment: &str, change: impl FnOnce(&mut Value)) -> io::Result<()> {
    let path = paths::data_dir()?.join("remote-devices.json");
    let mut profiles = device_profiles(&path)?;
    let profile = profiles.entry(environment).or_insert_with(|| json!({}));
    if !profile.is_object() || !(profile["names"].is_null() || profile["names"].is_object()) {
        return Err(io::Error::other("Invalid saved device settings."));
    }
    change(profile);
    paths::write_json(&path, &Value::Object(profiles))
}

fn device_label(device: &Value, id: &str, profile: &Value) -> String {
    [
        profile["names"][id].as_str(),
        device["displayName"].as_str(),
        device["deviceModel"].as_str(),
        device["deviceType"].as_str(),
        device["platform"].as_str(),
    ]
    .into_iter()
    .flatten()
    .map(|name| {
        name.trim()
            .chars()
            .filter(|ch| !ch.is_control())
            .take(80)
            .collect::<String>()
    })
    .find(|name| !name.is_empty())
    .unwrap_or_else(|| {
        let suffix: String = id
            .chars()
            .rev()
            .take(6)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        format!("Device {suffix}")
    })
}

#[derive(Clone, Copy)]
enum DeviceCommand {
    Select,
    Rename,
    Remove,
}
thread_local! {
    static QR_PREVIEW: RefCell<Option<Symbol>> = const { RefCell::new(None) };
}
pub unsafe fn draw_qr(dc: HDC, rect: RECT) {
    appearance::options_color(dc);
    FillRect(dc, &rect, GetStockObject(DC_BRUSH));
    QR_PREVIEW.with(|preview| {
        let borrowed = preview.borrow();
        let Some(symbol) = borrowed.as_ref() else {
            return;
        };
        // ISO QR symbols require a quiet zone four modules wide.
        let module =
            (rect.right - rect.left).min(rect.bottom - rect.top) / (symbol.width as i32 + 8);
        if module < 1 {
            return;
        }
        let side = module * (symbol.width as i32 + 8);
        let x = rect.left + (rect.right - rect.left - side) / 2;
        let y = rect.top + (rect.bottom - rect.top - side) / 2;
        FillRect(
            dc,
            &RECT {
                left: x,
                top: y,
                right: x + side,
                bottom: y + side,
            },
            GetStockObject(WHITE_BRUSH),
        );
        let offset_x = x + 4 * module;
        let offset_y = y + 4 * module;
        let black = GetStockObject(BLACK_BRUSH);
        for (row, colors) in symbol.dark.chunks_exact(symbol.width).enumerate() {
            for (col, color) in colors.iter().enumerate() {
                if *color == qrcode::Color::Dark {
                    let left = offset_x + col as i32 * module;
                    let top = offset_y + row as i32 * module;
                    FillRect(
                        dc,
                        &RECT {
                            left,
                            top,
                            right: left + module,
                            bottom: top + module,
                        },
                        black,
                    );
                }
            }
        }
    });
}

impl App {
    pub fn reset_remote(&mut self) {
        unsafe {
            KillTimer(self.w, PAIR_TIMER);
        }
        self.remote = State::default();
        self.pending
            .retain(|_, request| !matches!(request, Pending::Remote(_)));
        self.refresh_sleep_policy();
        self.update_remote_panel();
    }

    pub fn refresh_remote_on_connect(&mut self) {
        if host_window() {
            self.remote_request(Request::Status, Value::Null);
        } else {
            self.update_remote_panel();
        }
    }

    fn remote_pending(&self, kind: Request) -> bool {
        self.pending
            .values()
            .any(|request| matches!(request, Pending::Remote(p) if *p == kind))
    }

    fn remote_request(&mut self, kind: Request, params: Value) {
        if !self.remote_pending(kind) {
            self.req(Pending::Remote(kind), kind.method(), params);
        }
        self.update_remote_panel();
    }

    pub fn update_remote_panel(&self) {
        let Some((pane, ..)) = self.settings.as_ref() else {
            return;
        };
        let pane = *pane;
        let remote = &self.remote;
        let toggle_pending =
            self.remote_pending(Request::Enable) || self.remote_pending(Request::Disable);
        let pairing_pending = self.remote_pending(Request::Pair);
        let devices_pending =
            self.remote_pending(Request::Devices) || self.remote_pending(Request::Revoke);
        let hosting = host_window();
        unsafe {
            set(
                GetDlgItem(pane, STATUS),
                if !hosting {
                    "Remote is managed in the main Codex Lite window"
                } else if self.online {
                    remote.status.label()
                } else {
                    "Remote is available after sign-in"
                },
            );
            let pairing = remote.pairing.as_ref();
            let description = if let Some(pairing) = pairing {
                match (&pairing.code, pairing.qr.is_some()) {
                    (Some(code), true) => {
                        format!("Scan the QR code or enter {code} in Codex Remote on your phone.")
                    }
                    (Some(code), false) => format!("Enter {code} in Codex Remote on your phone."),
                    (None, _) => "Scan the QR code with your phone to pair it.".into(),
                }
            } else if !remote.detail.is_empty() {
                remote.detail.clone()
            } else if matches!(remote.status, Status::Errored) {
                PAIRING_CONFLICT_HELP.into()
            } else {
                "Pair a phone or computer to use Codex Lite remotely. Keep Lite open and this PC awake.".into()
            };
            QR_PREVIEW.with(|preview| {
                *preview.borrow_mut() =
                    pairing
                        .and_then(|pair| pair.qr.as_ref())
                        .map(|symbol| Symbol {
                            width: symbol.width(),
                            dark: symbol.to_colors(),
                        });
            });
            InvalidateRect(GetDlgItem(pane, QR), std::ptr::null(), 0);
            set(
                GetDlgItem(pane, KEEP_AWAKE as i32),
                if remote.keep_awake {
                    "Keep PC awake while hosting: On"
                } else {
                    "Keep PC awake while hosting: Off"
                },
            );
            set(GetDlgItem(pane, DETAIL), &description);
            let toggle = GetDlgItem(pane, TOGGLE as i32);
            set(
                toggle,
                if remote.status.enabled() {
                    "Turn off remote access"
                } else {
                    "Allow remote access"
                },
            );
            let can_toggle = !matches!(remote.status, Status::Unknown | Status::Unsupported);
            EnableWindow(
                toggle,
                (hosting && self.online && can_toggle && !toggle_pending) as i32,
            );
            EnableWindow(
                GetDlgItem(pane, REFRESH as i32),
                (hosting && self.online && !self.remote_pending(Request::Status)) as i32,
            );
            let pair = GetDlgItem(pane, PAIR as i32);
            set(
                pair,
                if remote.paired && pairing.is_none() {
                    "Device paired"
                } else {
                    "Pair a device"
                },
            );
            EnableWindow(
                pair,
                (hosting
                    && remote.ready()
                    && !toggle_pending
                    && !pairing_pending
                    && pairing.is_none()) as i32,
            );
            EnableWindow(
                GetDlgItem(pane, DEVICES as i32),
                (hosting && remote.ready() && !toggle_pending && !devices_pending) as i32,
            );
            EnableWindow(GetDlgItem(pane, KEEP_AWAKE as i32), hosting as i32);
        }
    }

    pub fn remote_status(&mut self, values: &Value) {
        let held = self.remote.holds_connection();
        let ready = self.remote.ready()
            && self.remote.environment.as_deref() == values["environmentId"].as_str();
        self.remote.status(values);
        if held && !self.remote.holds_connection() && self.online {
            self.schedule_idle_release();
        }
        if self.remote.pairing.is_none() {
            unsafe {
                KillTimer(self.w, PAIR_TIMER);
            }
        }
        self.refresh_sleep_policy();
        if !ready && self.remote.ready() && self.online && host_window() {
            self.remote_devices(Request::InspectDevices, None);
        }
        self.update_remote_panel();
    }

    pub unsafe fn remote_command(&mut self, action: usize) {
        let Some((pane, ..)) = self.settings.as_ref() else {
            return;
        };
        let pane = *pane;
        if matches!(action, OTHER | SSH) {
            let page = if action == SSH { "ssh" } else { "devices" };
            let result = windows_sys::Win32::UI::Shell::ShellExecuteW(
                pane,
                wide("open").as_ptr(),
                wide(&format!("codex://settings/connections/{page}")).as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            );
            if result <= 32 {
                self.remote.detail =
                    "Open Settings → Connections in the official Codex app.".into();
                self.update_remote_panel();
            }
            return;
        }
        if !self.online || !host_window() {
            return;
        }
        self.remote.detail.clear();
        match action {
            REFRESH => self.remote_request(Request::Status, Value::Null),
            TOGGLE if self.remote.status.enabled() => {
                self.remote_request(Request::Disable, json!({}));
            }
            TOGGLE if matches!(self.remote.status, Status::Disabled) => {
                if form::confirm_with_title(
                    pane,
                    "Allow remote access?",
                    "Paired devices can control Codex Lite on this PC. Remote access will reconnect when you reopen the app.",
                    "Allow",
                )
                {
                    self.remote_request(Request::Enable, json!({}));
                }
            }
            PAIR if self.remote.ready() && self.remote.pairing.is_none() => {
                if !self.remote.paired || form::confirm_with_title(
                    pane, "Pair another device?", "Create a pairing code for another device.", "Pair",
                ) {
                    self.remote_request(Request::Pair, json!({"manualCode":true}));
                }
            }
            DEVICES if self.remote.ready() => self.remote_devices(Request::Devices, None),
            KEEP_AWAKE => {
                self.remote.keep_awake = !self.remote.keep_awake;
                self.refresh_sleep_policy();
                self.update_remote_panel();
            }

            _ => {}
        }
    }

    fn remote_devices(&mut self, request: Request, cursor: Option<&str>) {
        if let Some(environment) = &self.remote.environment {
            let limit = if request == Request::InspectDevices {
                1
            } else {
                20
            };
            self.remote_request(
                request,
                json!({"environmentId":environment,"cursor":cursor,"limit":limit,"order":"desc"}),
            );
        }
    }

    pub fn check_remote_pairing(&mut self) {
        let Some(pairing) = &self.remote.pairing else {
            unsafe {
                KillTimer(self.w, PAIR_TIMER);
            }
            return;
        };
        if pairing.expired() {
            self.remote.pairing = None;
            self.remote.detail = "Pairing code expired. Choose Pair a device for a new one.".into();
            unsafe {
                KillTimer(self.w, PAIR_TIMER);
            }
            self.update_remote_panel();
        } else {
            self.remote_request(Request::CheckPair, json!({"pairingCode":pairing.token}));
        }
    }

    pub fn remote_reply(&mut self, request: Request, message: &Value) {
        if !message["error"].is_null() {
            if request == Request::InspectDevices {
                return;
            }
            if request == Request::Revoke {
                self.remote.revoking = None;
            }
            if request == Request::Status && message["error"]["code"] == -32601 {
                self.remote.status = Status::Unsupported;
            }
            let name = match request {
                Request::Pair => "Could not generate a pairing code.",
                Request::CheckPair => "Could not check pairing. The code expires automatically.",
                Request::Devices => "Could not load paired devices.",
                Request::Revoke => "Could not revoke device access.",
                _ => "The Remote request failed. Refresh status or check the official Codex app.",
            };
            self.remote.detail = name.into();
            if matches!(
                request,
                Request::Status | Request::Enable | Request::Disable
            ) {
                if let Some(detail) = message["error"]["message"]
                    .as_str()
                    .filter(|detail| !detail.is_empty())
                {
                    self.remote.detail = detail.chars().take(180).collect();
                }
            }
            self.update_remote_panel();
            return;
        }
        let values = &message["result"];
        match request {
            Request::Status | Request::Enable | Request::Disable => {
                self.remote_status(values);
            }
            Request::Pair
                if self.remote.ready()
                    && self.remote.environment.as_deref() == values["environmentId"].as_str() =>
            {
                self.remote.pairing = Pairing::read(values).filter(|pairing| !pairing.expired());
                if self.remote.pairing.is_some() {
                    unsafe {
                        SetTimer(self.w, PAIR_TIMER, 2500, None);
                    }
                } else {
                    self.remote.detail =
                        "The server did not return a valid manual pairing code.".into();
                }
            }
            Request::CheckPair if self.remote.pairing.is_some() && values["claimed"] == true => {
                self.remote.pairing = None;
                self.remote.paired = true;
                self.remote.detail = "Device paired. Open Paired devices to manage access.".into();
                unsafe {
                    KillTimer(self.w, PAIR_TIMER);
                }
            }
            Request::Devices => unsafe {
                self.remote.paired |= values["data"]
                    .as_array()
                    .is_some_and(|data| !data.is_empty());
                self.remote_device_menu(values);
            },
            Request::InspectDevices if self.remote.ready() => {
                if let Some(data) = values["data"].as_array() {
                    self.remote.paired = !data.is_empty();
                }
            }
            Request::Revoke => {
                self.remote.detail = "Device removed.".into();
                if let (Some(environment), Some(id)) =
                    (&self.remote.environment, self.remote.revoking.take())
                {
                    let _ = edit_device_profile(environment, |profile| {
                        if let Some(names) = profile["names"].as_object_mut() {
                            names.remove(&id);
                        }
                        if profile["selected"] == id {
                            profile["selected"] = Value::Null;
                        }
                    });
                }
                self.remote_devices(Request::InspectDevices, None);
            }
            _ => {}
        }
        self.update_remote_panel();
    }

    unsafe fn remote_device_menu(&mut self, values: &Value) {
        let Some((pane, ..)) = self.settings.as_ref() else {
            return;
        };
        let Some(environment) = self.remote.environment.clone() else {
            return;
        };
        let pane = *pane;
        let button = GetDlgItem(pane, DEVICES as i32);
        if IsWindowVisible(button) == 0 {
            return;
        }
        let profile = paths::data_dir()
            .ok()
            .and_then(|dir| device_profiles(&dir.join("remote-devices.json")).ok())
            .and_then(|mut profiles| profiles.remove(&environment))
            .unwrap_or(Value::Null);
        let devices: Vec<_> = values["data"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|device| {
                let id = device["clientId"].as_str().filter(|id| !id.is_empty())?;
                Some((id, device_label(device, id, &profile)))
            })
            .collect();
        let next = values["nextCursor"].as_str();
        let mut actions = Vec::new();
        const FIRST_ACTION: usize = 200;
        let choice = chatmenu::themed_popup(pane, button, 0, |menu| {
            if devices.is_empty() {
                chatmenu::add_row(menu, 101, "No paired devices", "", true, 0);
            }
            for (i, (id, label)) in devices.iter().enumerate() {
                let submenu = CreatePopupMenu();
                if submenu == 0 {
                    continue;
                }
                let selected = profile["selected"].as_str() == Some(*id);
                for (action, title) in [
                    (
                        DeviceCommand::Select,
                        if selected {
                            "Selected device"
                        } else {
                            "Select device"
                        },
                    ),
                    (DeviceCommand::Rename, "Rename device"),
                    (DeviceCommand::Remove, "Remove device"),
                ] {
                    chatmenu::add_row(
                        submenu,
                        FIRST_ACTION + actions.len(),
                        title,
                        "",
                        selected && matches!(action, DeviceCommand::Select),
                        0,
                    );
                    actions.push((i, action));
                }
                chatmenu::add_row(
                    menu,
                    i + 1,
                    label,
                    if selected { "✓" } else { "" },
                    false,
                    submenu,
                );
            }
            if next.is_some() {
                chatmenu::add_row(menu, 100, "More devices", "", false, 0);
            }
        });
        if choice == 100 && next.is_some() {
            self.remote_devices(Request::Devices, next);
        } else if let Some(&(i, action)) = choice
            .checked_sub(FIRST_ACTION)
            .and_then(|i| actions.get(i))
        {
            let (id, label) = &devices[i];
            match action {
                DeviceCommand::Select => {
                    self.remote.detail = match edit_device_profile(&environment, |profile| {
                        profile["selected"] = json!(id);
                    }) {
                        Ok(()) => format!("Selected device: {label}"),
                        Err(error) => format!("Could not save device selection. {error}"),
                    };
                }
                DeviceCommand::Rename => {
                    if let Some(fields) = form::show(
                        pane,
                        "Rename device",
                        vec![form::Field::text("Display name in Codex Lite", label)],
                    ) {
                        let name: String = fields[0]
                            .trim()
                            .chars()
                            .filter(|ch| !ch.is_control())
                            .take(80)
                            .collect();
                        if !name.is_empty() {
                            self.remote.detail =
                                match edit_device_profile(&environment, |profile| {
                                    profile["names"][*id] = json!(&name);
                                }) {
                                    Ok(()) => format!("Device renamed to {name}."),
                                    Err(error) => {
                                        format!("Could not save the device name. {error}")
                                    }
                                };
                        }
                    }
                }
                DeviceCommand::Remove => {
                    if form::confirm_with_title(
                        pane,
                        "Remove paired device?",
                        &format!("{label} will lose Remote access to this PC."),
                        "Remove",
                    ) {
                        self.remote.revoking = Some((*id).to_owned());
                        self.remote_request(
                            Request::Revoke,
                            json!({"environmentId":environment,"clientId":id}),
                        );
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_relay_status_controls_pairing_and_clears_stale_codes() {
        let mut state = State::default();
        state.status(&json!({"status":"disabled"}));
        assert!(!state.ready() && !state.holds_connection());
        state.status(&json!({"status":"connecting"}));
        assert!(!state.ready() && state.holds_connection());
        state.status(&json!({"status":"connected","environmentId":"first"}));
        assert!(state.ready() && state.holds_connection());
        let pairing = Pairing::read(&json!({
            "pairingCode":"test&scope=x",
            "manualPairingCode":"TEST-CODE",
            "expiresAt":1
        }))
        .unwrap();
        assert!(pairing.qr.is_some() && pairing.expired());
        state.pairing = Some(pairing);
        state.status(&json!({"status":"connected","environmentId":"second"}));
        assert!(state.ready() && state.pairing.is_none());
    }

    #[test]
    fn device_labels_prefer_saved_and_reported_names() {
        let device = json!({"displayName":" ","deviceModel":"Pixel 10","platform":"Android"});
        assert_eq!(
            device_label(&device, "client-123456", &Value::Null),
            "Pixel 10"
        );
        let profile = json!({"names":{"client-123456":"My phone"}});
        assert_eq!(device_label(&device, "client-123456", &profile), "My phone");
        assert_eq!(
            device_label(&Value::Null, "client-123456", &Value::Null),
            "Device 123456"
        );
    }
}
