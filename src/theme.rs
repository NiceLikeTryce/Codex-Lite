use super::*;
use std::{fs, io, path::PathBuf};
use windows_sys::Win32::{
    Graphics::GdiPlus::{
        GdipCreateBitmapFromScan0, GdipDeleteGraphics, GdipDisposeImage, GdipDrawImageRectI,
        GdipGetImageGraphicsContext, GdipGetImageHeight, GdipGetImageWidth, GdipLoadImageFromFile,
        GdipSetInterpolationMode, GdiplusShutdown, GdiplusStartup, GdiplusStartupInput,
        InterpolationModeHighQualityBicubic,
    },
    System::Registry::*,
};

pub const PRESETS: [&str; 7] = [
    "Dark Mode",
    "Light Mode",
    "Blackout",
    "Deep Blue",
    "Sea Glass",
    "Custom",
    "System",
];
const fn bgr(html: u32) -> u32 {
    (html & 0xff00) | ((html & 255) << 16) | (html >> 16)
}
const DARK_PLUS_PRESET: usize = 0;
pub const LIGHT_PRESET: usize = 1;
const BLACKOUT_PRESET: usize = 2;
const DEEP_BLUE_PRESET: usize = 3;
const SEA_GLASS_PRESET: usize = 4;
pub const CUSTOM_PRESET: usize = 5;
const SYSTEM_PRESET: usize = 6;

fn preset_index(name: &str) -> Option<usize> {
    match name {
        "Codex Dark" | "Codex DarkMode" => Some(DARK_PLUS_PRESET),
        "Codex Light" | "Codex LightMode" => Some(LIGHT_PRESET),
        "Midnight" => Some(BLACKOUT_PRESET),
        _ => PRESETS.iter().position(|preset| *preset == name),
    }
}

fn windows_preset() -> usize {
    let mut light = 1u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize").as_ptr(),
            wide("AppsUseLightTheme").as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&mut light as *mut u32).cast(),
            &mut size,
        )
    };
    if result == 0 && light == 0 {
        DARK_PLUS_PRESET
    } else {
        LIGHT_PRESET
    }
}

fn effective_preset(settings: &Settings) -> usize {
    if settings.preset == SYSTEM_PRESET {
        if Some(settings.colors) == fixed_palette(LIGHT_PRESET) {
            LIGHT_PRESET
        } else {
            DARK_PLUS_PRESET
        }
    } else {
        settings.preset
    }
}

pub fn refresh_system_theme() -> bool {
    THEME.with(|theme| {
        let mut active = theme.borrow_mut();
        if active.settings.preset != SYSTEM_PRESET {
            return false;
        }
        let palette = fixed_palette(windows_preset()).unwrap();
        if active.settings.colors == palette {
            return false;
        }
        let mut s = active.settings.clone();
        s.colors = palette;
        if let Ok(updated) = Theme::new(s) {
            *active = updated;
            return true;
        }
        false
    })
}

const BLACKOUT_GREY: u32 = 0x242424;
const LIGHT_COMPOSER: u32 = 0xf8f8f8;
// Dark+ inherits the Visual Studio Dark workbench colors in VS Code.
const DARK_PLUS: [u32; 5] = [0x1e1e1e, 0x252526, 0x252526, 0xd4d4d4, 0x007acc];
fn fixed_palette(preset: usize) -> Option<[u32; 5]> {
    Some(
        match preset {
            DARK_PLUS_PRESET => DARK_PLUS,
            LIGHT_PRESET => [0xffffff, 0xf9f9f9, 0xffffff, 0x1a1c1f, 0x339cff],
            BLACKOUT_PRESET => [0, BLACKOUT_GREY, 0, 0xe8e8ec, 0x91b8ff],
            SEA_GLASS_PRESET => [0x102624, 0x0a1d1d, 0x19332f, 0xe1f3e9, 0x91d9bb],
            _ => return None,
        }
        .map(bgr),
    )
}
pub const PLACEMENTS: [&str; 5] = ["Fit", "Fill", "Stretch", "Center", "Tile"];
pub const DEFAULTS: [u32; 5] = [0x220f06, 0x2c1808, 0x37200e, 0xf8f2df, 0xf0d47c];

fn deep_blue_palette(colors: [u32; 5]) -> [u32; 5] {
    // Some older profiles saved Dark Mode's palette under the Deep Blue preset.
    if colors == DARK_PLUS.map(bgr) {
        DEFAULTS
    } else {
        colors
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompletionAlerts {
    Off,
    Background,
    Always,
}
impl CompletionAlerts {
    pub const OPTIONS: [&str; 3] = ["Off", "When in the background", "Always"];
    pub fn from_index(index: usize) -> Self {
        match index {
            1 => Self::Background,
            2 => Self::Always,
            _ => Self::Off,
        }
    }
    fn read(value: &Value) -> Self {
        match (value.as_str(), value.as_bool()) {
            (Some("always"), _) => Self::Always,
            (Some("background"), _) | (_, Some(true)) => Self::Background,
            _ => Self::Off,
        }
    }
    fn key(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Background => "background",
            Self::Always => "always",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FontFamily(usize);

impl FontFamily {
    pub const NAMES: [&'static str; 10] = [
        UI_FONT,
        "Arial",
        "Calibri",
        "Consolas",
        "Courier New",
        "Georgia",
        "Tahoma",
        "Times New Roman",
        "Trebuchet MS",
        "Verdana",
    ];

    pub fn from_index(index: usize) -> Self {
        Self(if index < Self::NAMES.len() { index } else { 0 })
    }

    fn read(value: &Value) -> Option<Self> {
        let name = value.as_str()?;
        Self::NAMES
            .iter()
            .position(|candidate| *candidate == name)
            .map(Self)
    }

    pub fn index(self) -> usize {
        self.0
    }

    pub fn name(self) -> &'static str {
        Self::NAMES[self.0]
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct GeneralSettings {
    pub model: String,
    pub antigravity_model: String,
    pub visibility: models::Visibility,
    pub effort: String,
    pub antigravity_effort: String,
    pub hidden_efforts: std::collections::BTreeSet<String>,
    pub content_font: u32,
    pub content_face: FontFamily,
    pub code_font: u32,
    pub notifications: CompletionAlerts,
}
impl Default for GeneralSettings {
    fn default() -> Self {
        Self {
            model: "gpt-6.2-sol".into(),
            antigravity_model: String::new(),
            visibility: models::Visibility::default(),
            effort: "high".into(),
            antigravity_effort: String::new(),
            hidden_efforts: Default::default(),
            content_font: 15,
            content_face: FontFamily::default(),
            code_font: 13,
            notifications: CompletionAlerts::Off,
        }
    }
}
impl GeneralSettings {
    pub fn selected_model(&self) -> &str {
        if crate::antigravity::requested() { &self.antigravity_model } else { &self.model }
    }

    pub fn selected_effort(&self) -> &str {
        if crate::antigravity::requested() { &self.antigravity_effort } else { &self.effort }
    }

    fn read(value: &Value) -> Self {
        let defaults = Self::default();
        let size = |key: &str, default| {
            value[key]
                .as_u64()
                .filter(|n| (10..=26).contains(n))
                .map_or(default, |n| n as u32)
        };
        Self {
            model: value["model"]
                .as_str()
                .unwrap_or(&defaults.model)
                .to_owned(),
            visibility: models::Visibility::read(&value["modelVisibility"]),
            antigravity_model: strv(value, "antigravityModel").to_owned(),
            effort: value["effort"]
                .as_str()
                .unwrap_or(&defaults.effort)
                .to_owned(),
            antigravity_effort: strv(value, "antigravityEffort").to_owned(),
            hidden_efforts: entries(&value["hiddenEfforts"])
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect(),
            content_font: size("contentFont", defaults.content_font),
            content_face: FontFamily::read(&value["contentFontFamily"]).unwrap_or_default(),
            code_font: size("codeFont", defaults.code_font),
            notifications: CompletionAlerts::read(&value["notifications"]),
        }
    }
}

pub fn general<T>(use_value: impl FnOnce(&GeneralSettings) -> T) -> T {
    THEME.with(|theme| use_value(&theme.borrow().settings.general))
}

#[derive(Clone, PartialEq, Debug)]
pub struct WorkflowSettings {
    pub prevent_sleep: bool,
    pub workspace: String,
    pub data_dir: String,
    pub color_diff_markers: bool,
    pub context_usage: bool,
    pub steer_followups: bool,
}

impl Default for WorkflowSettings {
    fn default() -> Self {
        Self {
            prevent_sleep: true,
            workspace: crate::paths::DEFAULT_WORKSPACE.into(),
            data_dir: crate::paths::DEFAULT_ROOT.into(),
            color_diff_markers: false,
            context_usage: true,
            steer_followups: true,
        }
    }
}

impl WorkflowSettings {
    fn read(value: &Value) -> Self {
        let defaults = Self::default();
        Self {
            prevent_sleep: value["preventSleep"]
                .as_bool()
                .unwrap_or(defaults.prevent_sleep),
            workspace: value["workspace"]
                .as_str()
                .filter(|path| Path::new(path).is_absolute())
                .unwrap_or(&defaults.workspace)
                .to_owned(),
            data_dir: defaults.data_dir,
            color_diff_markers: value["colorDiffMarkers"].as_bool().unwrap_or_default(),
            context_usage: value["contextUsage"]
                .as_bool()
                .unwrap_or(defaults.context_usage),
            steer_followups: value["steerFollowups"]
                .as_bool()
                .unwrap_or(defaults.steer_followups),
        }
    }
}

pub fn workflow<T>(use_value: impl FnOnce(&WorkflowSettings) -> T) -> T {
    THEME.with(|theme| use_value(&theme.borrow().settings.workflow))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotificationSound {
    Silent,
    Windows,
    Codex,
}
impl NotificationSound {
    pub const OPTIONS: [&str; 3] = ["Silent", "Windows default sound", "Codex"];
    pub fn from_index(index: usize) -> Self {
        match index {
            0 => Self::Silent,
            1 => Self::Windows,
            _ => Self::Codex,
        }
    }
    fn read(value: &Value) -> Self {
        match (value.as_str(), value.as_bool()) {
            (Some("silent"), _) | (_, Some(false)) => Self::Silent,
            (Some("windows"), _) => Self::Windows,
            _ => Self::Codex,
        }
    }
    fn key(self) -> &'static str {
        match self {
            Self::Silent => "silent",
            Self::Windows => "windows",
            Self::Codex => "codex",
        }
    }
}

#[cfg(test)]
pub fn test_follow_up_mode(steer: bool) {
    THEME.with(|theme| theme.borrow_mut().settings.workflow.steer_followups = steer);
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Harness {
    #[default]
    Codex,
    Antigravity,
}

impl Harness {
    pub const LABELS: [&str; 2] = ["Codex", "Antigravity"];

    pub fn from_index(index: usize) -> Self {
        if index == 1 { Self::Antigravity } else { Self::Codex }
    }

    pub fn label(self) -> &'static str {
        Self::LABELS[self as usize]
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct ClientSettings {
    pub default_permissions: usize,
    pub ui_font_size: u32,
    pub ui_face: FontFamily,
    pub reduce_motion: bool,
    pub permission_notifications: bool,
    pub notification_sound: NotificationSound,
    pub close_to_tray: bool,
    pub antigravity: bool,
    pub default_harness: Harness,
    pub pointer_cursors: bool,
    pub shortcuts: shortcuts::Shortcuts,
}
impl Default for ClientSettings {
    fn default() -> Self {
        Self {
            default_permissions: 0,
            ui_font_size: 16,
            ui_face: FontFamily::default(),
            reduce_motion: false,
            permission_notifications: true,
            notification_sound: NotificationSound::Codex,
            close_to_tray: true,
            antigravity: false,
            default_harness: Harness::Codex,
            pointer_cursors: true,
            shortcuts: shortcuts::Shortcuts::default(),
        }
    }
}
impl ClientSettings {
    fn read(value: &Value) -> Self {
        let defaults = Self::default();
        Self {
            default_permissions: value["permissions"]
                .as_u64()
                .filter(|n| *n <= 2)
                .unwrap_or(0) as usize,
            ui_font_size: value["uiFontSize"]
                .as_u64()
                .filter(|n| (12..=18).contains(n))
                .map_or(defaults.ui_font_size, |n| n as u32),
            ui_face: FontFamily::read(&value["uiFontFamily"]).unwrap_or_default(),
            reduce_motion: value["reduceMotion"]
                .as_bool()
                .unwrap_or(defaults.reduce_motion),
            permission_notifications: value["permissionNotifications"]
                .as_bool()
                .unwrap_or(defaults.permission_notifications),
            notification_sound: NotificationSound::read(&value["notificationSound"]),
            close_to_tray: value["closeToTray"]
                .as_bool()
                .unwrap_or(defaults.close_to_tray),
            antigravity: value["antigravity"].as_bool().unwrap_or(false),
            default_harness: match value["defaultHarness"].as_str() {
                Some("Antigravity") => Harness::Antigravity,
                _ => Harness::Codex,
            },
            pointer_cursors: value["pointerCursors"]
                .as_bool()
                .unwrap_or(defaults.pointer_cursors),
            shortcuts: defaults.shortcuts.stored(&value["shortcuts"]),
        }
    }
}

pub fn client<T>(use_value: impl FnOnce(&ClientSettings) -> T) -> T {
    THEME.with(|theme| use_value(&theme.borrow().settings.client))
}

#[derive(Clone, PartialEq, Debug)]
pub struct Settings {
    pub colors: [u32; 5],
    pub scrollbar_colors: [Option<u32>; PRESETS.len()],
    pub image: String,
    pub preset: usize,
    pub deep_colors: [u32; 5],
    pub deep_wall: bool,
    pub startup: u32,
    pub placement: usize,
    pub transparency: u8,
    pub blur: u8,
    pub background: bool,
    pub auto_usage: bool,
    pub general: GeneralSettings,
    pub workflow: WorkflowSettings,
    pub client: ClientSettings,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            colors: DARK_PLUS.map(bgr),
            scrollbar_colors: [None; PRESETS.len()],
            preset: DARK_PLUS_PRESET,
            deep_colors: DEFAULTS,
            deep_wall: false,
            image: String::new(),
            startup: 0,
            placement: 0,
            transparency: 20,
            blur: 20,
            background: false,
            auto_usage: true,
            general: GeneralSettings::default(),
            workflow: WorkflowSettings::default(),
            client: ClientSettings::default(),
        }
    }
}
fn config_path() -> io::Result<PathBuf> {
    #[cfg(test)]
    let name = format!(
        "appearance-test-{}-{:?}.json",
        std::process::id(),
        std::thread::current().id()
    );
    #[cfg(not(test))]
    let name = "appearance.json";
    Ok(crate::paths::data_dir()?.join(name))
}
impl Settings {
    pub fn scrollbar_color(&self, hover: bool) -> u32 {
        if let Some(color) = self.scrollbar_colors[self.preset] {
            return color;
        }
        let background = self.colors[2];
        let light = effective_preset(self) == LIGHT_PRESET
            || (self.preset == CUSTOM_PRESET
                && (0..3)
                    .map(|shift| (background >> (shift * 8)) & 255)
                    .sum::<u32>()
                    >= 576);
        let contrast = if light { 0 } else { 255 };
        let amount = if hover { 24 } else { 17 };
        [0, 8, 16].into_iter().fold(0, |color, shift| {
            let component = (background >> shift) & 255;
            color | (((component * (100 - amount) + contrast * amount + 50) / 100) << shift)
        })
    }

    pub fn apply_preset(&mut self, i: usize) {
        if self.preset == DEEP_BLUE_PRESET {
            self.deep_colors = deep_blue_palette(self.colors);
            self.deep_wall = self.background;
        }
        if i == CUSTOM_PRESET || i >= PRESETS.len() {
            self.preset = CUSTOM_PRESET;
            return;
        }
        self.colors = fixed_palette(if i == SYSTEM_PRESET {
            windows_preset()
        } else {
            i
        })
        .unwrap_or_else(|| deep_blue_palette(self.deep_colors));
        self.background = i == DEEP_BLUE_PRESET && self.deep_wall;
        self.preset = i;
    }
    fn load() -> Self {
        let mut s = Self::default();
        if let Some(v) = config_path()
            .ok()
            .and_then(|p| fs::read(p).ok())
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        {
            if let Some(a) = v["colors"].as_array() {
                if a.len() == 5 {
                    for (i, v) in a.iter().enumerate() {
                        if let Some(c) = v.as_u64().filter(|n| *n <= 0xffffff) {
                            s.colors[i] = c as u32;
                        }
                    }
                }
            }
            if let Some(colors) = v["scrollbarColors"].as_array() {
                for (slot, color) in s.scrollbar_colors.iter_mut().zip(colors) {
                    *slot = color
                        .as_u64()
                        .filter(|value| *value <= 0xffffff)
                        .map(|value| value as u32);
                }
            }
            let percent = |key: &str| v[key].as_u64().map(|x| x.min(100) as u8).unwrap_or(20);
            s.placement = PLACEMENTS
                .iter()
                .position(|p| *p == strv(&v, "placement"))
                .unwrap_or(0);
            s.blur = percent("blur");
            s.transparency = percent("transparency");
            s.auto_usage = v["autoUsage"].as_bool().unwrap_or(true);
            s.background = v["showBackground"].as_bool().unwrap_or_default();
            s.general = GeneralSettings::read(&v["general"]);
            s.workflow = WorkflowSettings::read(&v["workflow"]);
            s.client = ClientSettings::read(&v["client"]);
            s.preset = preset_index(strv(&v, "preset")).unwrap_or(
                if v["colors"].is_array() {
                    DEEP_BLUE_PRESET
                } else {
                    DARK_PLUS_PRESET
                },
            );
            if let Some(palette) = fixed_palette(if s.preset == SYSTEM_PRESET {
                windows_preset()
            } else {
                s.preset
            }) {
                s.colors = palette;
            }
            let saved_deep_colors = serde_json::from_value(v["deepColors"].clone()).unwrap_or(
                if s.preset == DEEP_BLUE_PRESET {
                    s.colors
                } else {
                    DEFAULTS
                },
            );
            s.deep_colors = deep_blue_palette(saved_deep_colors);
            if s.preset == DEEP_BLUE_PRESET && s.colors == DARK_PLUS.map(bgr) {
                s.colors = s.deep_colors;
            }
            s.deep_wall = v["deepWallpaper"]
                .as_bool()
                .unwrap_or(s.preset == DEEP_BLUE_PRESET && s.background);
            s.image = strv(&v, "wallpaper").to_owned();
        }
        if let Some(paths) = crate::paths::initial() {
            s.workflow.workspace.clone_from(&paths.workspace);
            s.workflow.data_dir.clone_from(&paths.data_dir);
        }
        s.startup = launch_mode();
        s
    }
    pub fn export_theme(&self) -> Value {
        json!({
            "format":"codex-lite-theme","version":1,
            "preset":PRESETS[self.preset],"colors":self.colors,
            "scrollbarColor":self.scrollbar_colors[self.preset],
            "transparency":self.transparency,"blur":self.blur,
            "uiFontSize":self.client.ui_font_size,
            "uiFontFamily":self.client.ui_face.name(),
            "contentFontFamily":self.general.content_face.name(),
            "contentFontSize":self.general.content_font,"codeFontSize":self.general.code_font
        })
    }

    pub fn import_theme(&mut self, theme: &Value) -> io::Result<()> {
        let invalid =
            || io::Error::new(io::ErrorKind::InvalidData, "Invalid Codex Lite theme file.");
        if theme["format"] != "codex-lite-theme" || theme["version"] != 1 {
            return Err(invalid());
        }
        let values = theme["colors"]
            .as_array()
            .filter(|colors| colors.len() == 5)
            .ok_or_else(invalid)?;
        let mut colors = [0; 5];
        for (slot, value) in colors.iter_mut().zip(values) {
            *slot = value
                .as_u64()
                .filter(|color| *color <= 0xffffff)
                .map(|color| color as u32)
                .ok_or_else(invalid)?;
        }
        let number = |key: &str, minimum, maximum| {
            theme[key]
                .as_u64()
                .filter(|n| (minimum..=maximum).contains(n))
                .map(|n| n as u32)
                .ok_or_else(invalid)
        };
        let transparency = number("transparency", 0, 100)? as u8;
        let blur = number("blur", 0, 100)? as u8;
        let ui = number("uiFontSize", 12, 18)?;
        let font = number("contentFontSize", 10, 26)?;
        let code = number("codeFontSize", 10, 26)?;
        let scrollbar = if theme["scrollbarColor"].is_null() {
            None
        } else {
            Some(number("scrollbarColor", 0, 0xffffff)?)
        };
        let preset = preset_index(strv(theme, "preset")).ok_or_else(invalid)?;
        if preset == DEEP_BLUE_PRESET {
            colors = deep_blue_palette(colors);
        }
        if fixed_palette(preset).is_some_and(|palette| palette != colors) {
            return Err(invalid());
        }
        if preset == DEEP_BLUE_PRESET {
            self.deep_colors = colors;
            self.deep_wall = self.background;
        }
        self.preset = preset;
        self.colors = if preset == SYSTEM_PRESET {
            fixed_palette(windows_preset()).unwrap()
        } else {
            colors
        };
        self.scrollbar_colors[preset] = scrollbar;
        self.transparency = transparency;
        self.blur = blur;
        self.client.ui_font_size = ui;
        if let Some(face) = FontFamily::read(&theme["uiFontFamily"]) {
            self.client.ui_face = face;
        }
        if let Some(face) = FontFamily::read(&theme["contentFontFamily"]) {
            self.general.content_face = face;
        }
        self.general.content_font = font;
        self.general.code_font = code;
        Ok(())
    }

    pub fn commit(&self) -> io::Result<()> {
        let next = Theme::new(self.clone())?;
        let dest = config_path()?;
        let tmp = dest.with_extension(format!("{}.tmp", std::process::id()));
        fs::write(
            &tmp,
            serde_json::to_vec_pretty(
                &json!({"preset":PRESETS[self.preset],"deepColors":self.deep_colors,"deepWallpaper":self.deep_wall,"colors":self.colors,"scrollbarColors":self.scrollbar_colors,"wallpaper":self.image,"placement":PLACEMENTS[self.placement],"blur":self.blur,"transparency":self.transparency,"showBackground":self.background,"autoUsage":self.auto_usage,
                    "general": {"model":self.general.model,"effort":self.general.effort,
                        "antigravityModel":self.general.antigravity_model,"antigravityEffort":self.general.antigravity_effort,
                        "modelVisibility":self.general.visibility.stored(),
                        "hiddenEfforts":self.general.hidden_efforts,
                    "contentFont":self.general.content_font,"contentFontFamily":self.general.content_face.name(),"codeFont":self.general.code_font,
                    "notifications":self.general.notifications.key()},
                    "workflow": {"preventSleep":self.workflow.prevent_sleep,"workspace":self.workflow.workspace,
                    "colorDiffMarkers":self.workflow.color_diff_markers,"contextUsage":self.workflow.context_usage,"steerFollowups":self.workflow.steer_followups},
                    "client": {"permissions":self.client.default_permissions,"uiFontSize":self.client.ui_font_size,"uiFontFamily":self.client.ui_face.name(),
                    "reduceMotion":self.client.reduce_motion,"permissionNotifications":self.client.permission_notifications,
                    "notificationSound":self.client.notification_sound.key(),"closeToTray":self.client.close_to_tray,"pointerCursors":self.client.pointer_cursors,
                    "antigravity":self.client.antigravity,"defaultHarness":self.client.default_harness.label(),
                    "shortcuts":self.client.shortcuts.labels()}}),
            )?,
        )?;
        let old = launch_mode();
        if old != self.startup {
            if let Err(e) = set_launch(self.startup) {
                let _ = fs::remove_file(&tmp);
                return Err(e);
            }
        }
        if let Err(e) = fs::rename(&tmp, dest) {
            if old != self.startup {
                let _ = set_launch(old);
            }
            return Err(e);
        }
        if let Err(e) = crate::paths::save(&crate::paths::Locations {
            workspace: self.workflow.workspace.clone(),
            data_dir: self.workflow.data_dir.clone(),
        }) {
            if old != self.startup {
                let _ = set_launch(old);
            }
            return Err(e);
        }
        THEME.with(|t| *t.borrow_mut() = next);
        Ok(())
    }
}
#[cfg(test)]
const RUN: &str = "Software\\CodexLiteTests\\Startup";
#[cfg(not(test))]
const RUN: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const NAME: &str = "Codex Lite";
fn launch_command(mode: u32) -> io::Result<String> {
    let exe = std::env::current_exe()?;
    Ok(format!(
        r#""{}"{}"#,
        exe.display(),
        if mode == 2 { " --minimized" } else { "" }
    ))
}
pub fn launch_mode() -> u32 {
    unsafe {
        let mut buf = vec![0u16; 32768];
        let mut bytes = (buf.len() * 2) as u32;
        if RegGetValueW(
            HKEY_CURRENT_USER,
            wide(RUN).as_ptr(),
            wide(NAME).as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut bytes,
        ) != 0
        {
            return 0;
        }
        let value =
            String::from_utf16_lossy(&buf[..buf.iter().position(|c| *c == 0).unwrap_or(buf.len())]);
        for mode in [1, 2] {
            if launch_command(mode).is_ok_and(|s| s.eq_ignore_ascii_case(&value)) {
                return mode;
            }
        }
        0
    }
}
fn set_launch(mode: u32) -> io::Result<()> {
    unsafe {
        let r = if mode == 0 {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, wide(RUN).as_ptr(), wide(NAME).as_ptr())
        } else {
            let value = wide(&launch_command(mode)?);
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                wide(RUN).as_ptr(),
                wide(NAME).as_ptr(),
                REG_SZ,
                value.as_ptr().cast(),
                (value.len() * 2) as u32,
            )
        };
        if r == 0 || (mode == 0 && r == 2) {
            Ok(())
        } else {
            Err(io::Error::from_raw_os_error(r as i32))
        }
    }
}
const WIDTH: usize = 640;
const HEIGHT: usize = 360;
static DEFAULT_ART: &[u8; WIDTH * HEIGHT * 3] = include_bytes!("../assets/luminous-jellyfish.bgr");
struct Picture {
    bytes: Vec<u8>,
    width: usize,
    height: usize,
    original: (i32, i32),
}
struct Theme {
    settings: Settings,
    image: Option<Picture>,
    glass: Vec<u8>,
}
impl Theme {
    fn new(mut settings: Settings) -> io::Result<Self> {
        if settings.preset == SYSTEM_PRESET {
            settings.colors = fixed_palette(windows_preset()).unwrap();
        }
        let image = if !settings.background || settings.image.is_empty() {
            None
        } else {
            Some(decode(&settings.image)?)
        };
        let glass = if settings.background {
            glass_pixels(
                image
                    .as_ref()
                    .map_or(DEFAULT_ART.as_slice(), |i| i.bytes.as_slice()),
                image
                    .as_ref()
                    .map_or((WIDTH, HEIGHT), |i| (i.width, i.height)),
                settings.colors[2],
                settings.blur,
                settings.transparency,
            )
        } else {
            Vec::new()
        };
        Ok(Self {
            settings,
            image,
            glass,
        })
    }
}
thread_local! {static THEME:RefCell<Theme>=RefCell::new({let mut s=Settings::load();Theme::new(s.clone()).unwrap_or_else(|_|{s.image.clear();Theme::new(s).unwrap()})});}
pub fn has_background() -> bool {
    THEME.with(|t| t.borrow().settings.background)
}
#[cfg(test)]
pub fn enable_test_wallpaper() {
    let mut settings = Settings::default();
    settings.background = true;
    THEME.with(|theme| *theme.borrow_mut() = Theme::new(settings).unwrap());
}

pub fn font_sizes() -> (u32, u32) {
    THEME.with(|theme| {
        let theme = theme.borrow();
        (
            theme.settings.general.content_font,
            theme.settings.general.code_font,
        )
    })
}
pub fn completion_preferences() -> (CompletionAlerts, NotificationSound) {
    // Separate Codex Lite windows can share settings while running in different processes.
    if !cfg!(test) {
        if let Some(saved) = config_path()
            .ok()
            .and_then(|path| fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        {
            return (
                CompletionAlerts::read(&saved["general"]["notifications"]),
                NotificationSound::read(&saved["client"]["notificationSound"]),
            );
        }
    }
    THEME.with(|theme| {
        let theme = theme.borrow();
        (theme.settings.general.notifications, theme.settings.client.notification_sound)
    })
}
pub fn current() -> Settings {
    THEME.with(|t| t.borrow().settings.clone())
}

#[cfg(test)]
pub(super) fn test_palette(settings: Settings) {
    THEME.with(|theme| *theme.borrow_mut() = Theme::new(settings).unwrap());
}
pub fn placement() -> (usize, i32, i32) {
    THEME.with(|t| {
        let t = t.borrow();
        let (w, h) = t
            .image
            .as_ref()
            .map_or((WIDTH as i32, HEIGHT as i32), |i| i.original);
        (t.settings.placement, w, h)
    })
}
pub fn pixels(glass: bool, f: impl FnOnce(&[u8], usize, usize)) {
    THEME.with(|t| {
        let t = t.borrow();
        let (original, w, h) = t
            .image
            .as_ref()
            .map_or((DEFAULT_ART.as_slice(), WIDTH, HEIGHT), |i| {
                (i.bytes.as_slice(), i.width, i.height)
            });
        f(if glass { &t.glass } else { original }, w, h);
    })
}
pub fn scrollbar_color(hover: bool) -> u32 {
    THEME.with(|theme| theme.borrow().settings.scrollbar_color(hover))
}
pub fn is_light() -> bool {
    THEME.with(|theme| effective_preset(&theme.borrow().settings) == LIGHT_PRESET)
}
pub fn is_dark_mode() -> bool {
    THEME.with(|theme| effective_preset(&theme.borrow().settings) == DARK_PLUS_PRESET)
}
pub fn dark_preset() -> bool {
    THEME.with(|theme| {
        matches!(
            effective_preset(&theme.borrow().settings),
            DARK_PLUS_PRESET | BLACKOUT_PRESET | DEEP_BLUE_PRESET | SEA_GLASS_PRESET
        )
    })
}

// The installed Codex light palette uses white surfaces, a near-white sidebar,
// neutral interactive colors and blue accents.
fn light_color(c: u32, colors: [u32; 5]) -> u32 {
    if c == appearance::COMPOSER {
        return bgr(LIGHT_COMPOSER);
    }
    if let Some(index) = DEFAULTS.iter().position(|base| *base == c) {
        return colors[index];
    }
    match (c & 255, (c >> 8) & 255, (c >> 16) & 255) {
        (14, 63, 79) | (18, 62, 78) | (18, 70, 83) => bgr(0xededed),
        (34, 117, 138) | (54, 139, 151) | (38, 92, 111) => bgr(0xe5e5e5),
        (26, 94, 111) => bgr(0xe5e5e5),
        (11, 45, 64) => bgr(0xf5f5f5),
        (35, 79, 101) | (51, 75, 83) => bgr(0xe5e5e5),
        (152, 192, 207) | (167, 195, 212) | (105, 169, 186) => bgr(0x606060),
        (155, 176, 180) | (123, 138, 142) => bgr(0x929292),
        (108, 232, 217) | (182, 189, 255) | (211, 235, 242) | (121, 224, 211) | (160, 251, 241) => {
            colors[3]
        }
        (148, 244, 190) => bgr(0x18743a),
        (255, 178, 182) => bgr(0x9c302e),
        (17, 60, 57) => bgr(0xdaf3df),
        (68, 36, 53) => bgr(0xffe4e4),
        (17, 52, 71) => bgr(0xededed),
        (r, g, b) if r + g + b > 450 => colors[3],
        _ => bgr(0xededed),
    }
}

// Preserve the designed shade differences while mapping them to the user's palette.
pub fn color(c: u32) -> u32 {
    THEME.with(|t| {
        let t = t.borrow();
        let colors = t.settings.colors;
        let preset = effective_preset(&t.settings);
        if preset == LIGHT_PRESET {
            return light_color(c, colors);
        }
        if preset == DEEP_BLUE_PRESET && colors == DEFAULTS {
            return c;
        }
        let blackout = preset == BLACKOUT_PRESET;
        let c = if c == appearance::COMPOSER {
            if blackout {
                return bgr(BLACKOUT_GREY);
            }
            appearance::SURFACE
        } else {
            c
        };
        if matches!(
            preset,
            DARK_PLUS_PRESET | BLACKOUT_PRESET | SEA_GLASS_PRESET
        ) {
            let dark_plus = preset == DARK_PLUS_PRESET;
            for (i, base) in DEFAULTS.into_iter().enumerate() {
                if c == base {
                    return colors[i];
                }
            }
            return match (c & 255, (c >> 8) & 255, (c >> 16) & 255) {
                (108, 232, 217) if dark_plus => bgr(0x4ec9b0),
                (182, 189, 255) if dark_plus => bgr(0x9cdcfe),
                (152, 192, 207) | (167, 195, 212) if dark_plus => bgr(0xa6a6a6),
                (35, 79, 101) if dark_plus => bgr(0x454545),
                (148, 244, 190) => bgr(0x89ce9c),
                (255, 178, 182) => bgr(0xf29d99),
                (17, 60, 57) => bgr(0x20392c),
                (68, 36, 53) => bgr(0x45272c),
                (108, 232, 217) | (182, 189, 255) | (211, 235, 242) => colors[3],
                (152, 192, 207) | (167, 195, 212) => bgr(0xa4a4a4),
                (35, 79, 101) => bgr(0x393939),
                (r, g, b) if r + g + b > 450 => colors[3],
                (r, g, b) if r + g + b > 260 => colors[4],
                _ => {
                    if blackout {
                        bgr(0x151515)
                    } else {
                        colors[2]
                    }
                }
            };
        }
        if colors == DEFAULTS {
            return c;
        }
        let dist = |a: u32, b: u32| {
            [0, 8, 16]
                .iter()
                .map(|k| {
                    let d = ((a >> k) & 255) as i32 - ((b >> k) & 255) as i32;
                    d * d
                })
                .sum::<i32>()
        };
        let i = (0..5).min_by_key(|i| dist(c, DEFAULTS[*i])).unwrap();
        [0, 8, 16].iter().fold(0, |sum, k| {
            let ch = |v: u32| ((v >> k) & 255) as i32;
            sum | (((ch(colors[i]) + ch(c) - ch(DEFAULTS[i])).clamp(0, 255) as u32) << k)
        })
    })
}
fn glass_pixels(
    input: &[u8],
    (width, height): (usize, usize),
    panel: u32,
    blur: u8,
    transparency: u8,
) -> Vec<u8> {
    let radius = (blur as isize * 20 + 50) / 100;
    let kernel = (2 * radius + 1) as u32;
    let mix = u32::from(transparency);
    let mut tmp = vec![0u8; input.len()];
    let mut out = vec![0; input.len()];
    for y in 0..height {
        for x in 0..width {
            for c in 0..3 {
                let total: u32 = (-radius..=radius)
                    .map(|d| {
                        input[(y * width + (x as isize + d).clamp(0, width as isize - 1) as usize)
                            * 3
                            + c] as u32
                    })
                    .sum();
                tmp[(y * width + x) * 3 + c] = (total / kernel) as u8;
            }
        }
    }
    for y in 0..height {
        for x in 0..width {
            for c in 0..3 {
                let total: u32 = (-radius..=radius)
                    .map(|d| {
                        tmp[(((y as isize + d).clamp(0, height as isize - 1) as usize) * width + x)
                            * 3
                            + c] as u32
                    })
                    .sum();
                let base = (panel >> ((2 - c) * 8)) & 255;
                out[(y * width + x) * 3 + c] =
                    ((base * (100 - mix) + (total / kernel) * mix + 50) / 100) as u8;
            }
        }
    }
    out
}
fn decode(path: &str) -> io::Result<Picture> {
    unsafe {
        let fail = || {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "Choose a readable PNG, JPEG, or BMP wallpaper.",
            )
        };
        let mut token = 0;
        let mut init: GdiplusStartupInput = zeroed();
        init.GdiplusVersion = 1;
        init.SuppressExternalCodecs = 1;
        if GdiplusStartup(&mut token, &init, std::ptr::null_mut()) != 0 {
            return Err(fail());
        }
        let mut src = std::ptr::null_mut();
        let mut dst = std::ptr::null_mut();
        let mut graphics = std::ptr::null_mut();
        let mut out = Vec::new();
        let mut original = (0, 0);
        let (mut width, mut height) = (0usize, 0usize);
        let ok = (|| {
            if GdipLoadImageFromFile(wide(path).as_ptr(), &mut src) != 0 {
                return false;
            }
            let (mut w, mut h) = (0, 0);
            if GdipGetImageWidth(src, &mut w) != 0
                || GdipGetImageHeight(src, &mut h) != 0
                || w == 0
                || h == 0
            {
                return false;
            }
            original = (w as i32, h as i32);
            let scale = (WIDTH as f64 / w as f64).min(HEIGHT as f64 / h as f64);
            width = (((w as f64 * scale / 4.0).round() as usize) * 4).clamp(4, WIDTH);
            height = ((h as f64 * scale).round() as usize).clamp(1, HEIGHT);
            out.resize(width * height * 3, 0u8);
            if GdipCreateBitmapFromScan0(
                width as i32,
                height as i32,
                (width * 3) as i32,
                0x21808,
                out.as_mut_ptr(),
                &mut dst,
            ) != 0
            {
                return false;
            }
            if GdipGetImageGraphicsContext(dst.cast(), &mut graphics) != 0 {
                return false;
            }
            GdipSetInterpolationMode(graphics, InterpolationModeHighQualityBicubic);
            GdipDrawImageRectI(graphics, src, 0, 0, width as i32, height as i32) == 0
        })();
        if !graphics.is_null() {
            GdipDeleteGraphics(graphics);
        }
        if !dst.is_null() {
            GdipDisposeImage(dst.cast());
        }
        if !src.is_null() {
            GdipDisposeImage(src);
        }
        GdiplusShutdown(token);
        if ok {
            Ok(Picture {
                original,
                bytes: out,
                width,
                height,
            })
        } else {
            Err(fail())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn theme_files_round_trip_without_personal_settings() {
        let mut source = Settings::default();
        source.apply_preset(CUSTOM_PRESET);
        source.colors[0] = 0x332211;
        source.scrollbar_colors[CUSTOM_PRESET] = Some(0x998877);
        source.general.code_font = 19;
        source.transparency = 77;
        source.image = "private wallpaper path".into();
        let exported = source.export_theme();
        assert!(!exported.to_string().contains("private wallpaper path"));
        let mut destination = Settings::default();
        destination.workflow.workspace = r"C:\My workspace".into();
        let workspace = destination.workflow.workspace.clone();
        destination.import_theme(&exported).unwrap();
        assert_eq!(destination.export_theme(), exported);
        assert_eq!(destination.workflow.workspace, workspace);
        assert!(destination.image.is_empty());
        assert!(destination
            .import_theme(&json!({"format":"codex-lite-theme","version":1}))
            .is_err());
        assert_eq!(destination.export_theme(), exported);

        for (preset, name, legacy) in [
            (DARK_PLUS_PRESET, "Dark Mode", "Codex DarkMode"),
            (LIGHT_PRESET, "Light Mode", "Codex LightMode"),
        ] {
            source.apply_preset(preset);
            let mut exported = source.export_theme();
            assert_eq!(exported["preset"], name);
            exported["preset"] = json!(legacy);
            destination.import_theme(&exported).unwrap();
            assert_eq!(destination.preset, preset);
            assert_eq!(destination.export_theme()["preset"], name);
        }
    }

    #[test]
    fn requested_workflow_and_client_defaults_are_used_for_missing_settings() {
        let workflow = WorkflowSettings::read(&Value::Null);
        assert!(workflow.prevent_sleep && workflow.steer_followups && workflow.context_usage);
        let client = ClientSettings::read(&Value::Null);
        assert!(client.permission_notifications && client.close_to_tray);
        assert!(client.pointer_cursors);
        assert!(!ClientSettings::read(&json!({"pointerCursors": false})).pointer_cursors);
        assert_eq!(client.notification_sound, NotificationSound::Codex);
        assert_eq!(
            ClientSettings::read(&json!({"notificationSound":"windows"})).notification_sound,
            NotificationSound::Windows
        );
        assert_eq!(
            ClientSettings::read(&json!({"notificationSound":false})).notification_sound,
            NotificationSound::Silent
        );
    }

    #[test]
    fn deep_blue_recovers_the_original_palette_from_legacy_dark_values() {
        let path = config_path().unwrap();
        let dark = DARK_PLUS.map(bgr);
        for preset in [DARK_PLUS_PRESET, DEEP_BLUE_PRESET] {
            fs::write(
                &path,
                json!({"preset": PRESETS[preset], "colors": dark, "deepColors": dark}).to_string(),
            ).unwrap();
            let mut settings = Settings::load();
            if preset == DARK_PLUS_PRESET {
                assert_eq!(settings.colors, dark);
                settings.apply_preset(DEEP_BLUE_PRESET);
            }
            assert_eq!(settings.colors, DEFAULTS);
            assert_eq!(settings.deep_colors, DEFAULTS);
            test_palette(settings);
            assert_eq!(color(appearance::COMPOSER), appearance::COMPOSER);
            assert_eq!(color(appearance::CANVAS), DEFAULTS[0]);
        }
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn presets_restore_deep_blue_and_match_shell_tokens() {
        let mut s = Settings::default();
        assert_eq!(s.preset, DARK_PLUS_PRESET);
        assert!(!s.background);
        assert_eq!(PRESETS[DEEP_BLUE_PRESET - 1], "Blackout");
        for preset in [
            DARK_PLUS_PRESET,
            BLACKOUT_PRESET,
            DEEP_BLUE_PRESET,
            SEA_GLASS_PRESET,
        ] {
            s.apply_preset(preset);
            assert!(s.scrollbar_color(false) > s.colors[2]);
            assert!(s.scrollbar_color(true) > s.scrollbar_color(false));
        }
        s.apply_preset(LIGHT_PRESET);
        assert!(s.scrollbar_color(false) < s.colors[2]);
        s.scrollbar_colors[LIGHT_PRESET] = Some(bgr(0x82a2ac));
        assert_eq!(s.scrollbar_color(true), bgr(0x82a2ac));
        s.apply_preset(DARK_PLUS_PRESET);
        assert_eq!(s.scrollbar_colors[DARK_PLUS_PRESET], None);
        assert_eq!(s.scrollbar_colors[LIGHT_PRESET], Some(bgr(0x82a2ac)));
        s.apply_preset(DEEP_BLUE_PRESET);
        s.colors[4] = 0x243f52;
        s.background = false;
        let original = s.colors;
        s.apply_preset(DARK_PLUS_PRESET);
        assert_eq!(s.colors, [0x1e1e1e, 0x262525, 0x262525, 0xd4d4d4, 0xcc7a00]);
        assert!(!s.background);
        s.apply_preset(LIGHT_PRESET);
        assert_eq!(s.colors[0], 0xffffff);
        assert_eq!(s.colors[3], bgr(0x1a1c1f));
        s.apply_preset(BLACKOUT_PRESET);
        assert_eq!(&s.colors[..3], &[0, BLACKOUT_GREY, 0]);
        let previous = THEME.with(|theme| theme.replace(Theme::new(s.clone()).unwrap()));
        assert_eq!(color(appearance::COMPOSER), BLACKOUT_GREY);
        assert_eq!(color(appearance::SURFACE), 0);
        THEME.with(|theme| theme.replace(previous));
        s.apply_preset(SEA_GLASS_PRESET);
        s.apply_preset(DEEP_BLUE_PRESET);
        assert_eq!(s.colors, original);
        assert!(!s.background);
    }
    #[test]
    fn wallpaper_blend_and_custom_settings_round_trip() {
        let dir = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .to_owned();
        let file = dir.join("wallpaper-test.bmp");
        let mut bmp = vec![0u8; 54 + 32 * 32 * 3];
        bmp[..2].copy_from_slice(b"BM");
        let size = bmp.len() as u32;
        bmp[2..6].copy_from_slice(&size.to_le_bytes());
        bmp[10] = 54;
        bmp[14] = 40;
        bmp[18] = 32;
        bmp[22] = 32;
        bmp[26] = 1;
        bmp[28] = 24;
        for pix in bmp[54..].chunks_exact_mut(3) {
            pix.copy_from_slice(&[25, 100, 200]);
        }
        fs::write(&file, bmp).unwrap();
        let mut s = Settings::default();
        s.apply_preset(CUSTOM_PRESET);
        s.background = true;
        s.image = file.to_string_lossy().into();
        s.startup = 2;
        s.colors[2] = 0x281e14;
        s.placement = 3;
        s.general.content_font = 18;
        s.general.content_face = FontFamily::from_index(7);
        s.general.code_font = 16;
        s.general.model = String::new();
        s.general.effort = "medium".into();
        s.general.hidden_efforts.insert("ultra".into());
        s.general.notifications = CompletionAlerts::Always;
        s.scrollbar_colors[CUSTOM_PRESET] = Some(bgr(0xac8460));
        s.workflow = WorkflowSettings {
            prevent_sleep: true,
            workspace: dir.to_string_lossy().into(),
            data_dir: crate::paths::DEFAULT_ROOT.into(),
            color_diff_markers: true,
            context_usage: true,
            steer_followups: true,
        };
        s.client = ClientSettings {
            default_permissions: 1,
            ui_font_size: 17,
            ui_face: FontFamily::from_index(1),
            reduce_motion: true,
            permission_notifications: true,
            notification_sound: NotificationSound::Silent,
            close_to_tray: true,
            antigravity: true,
            default_harness: Harness::Antigravity,
            pointer_cursors: true,
            shortcuts: shortcuts::Shortcuts::default(),
        };
        s.commit().unwrap();
        assert_eq!(Settings::load(), s);
        assert!(document::diff("Example").contains(r"\f0 Times New Roman;"));
        let mut imported = Settings::default();
        imported.import_theme(&s.export_theme()).unwrap();
        assert_eq!(imported.general.content_face, s.general.content_face);
        assert_eq!(imported.client.ui_face, s.client.ui_face);
        assert_eq!(launch_mode(), 2);
        pixels(true, |px, w, h| {
            let i = (h / 2 * w + w / 2) * 3;
            for (expected, b) in [37i32, 44, 56].iter().zip(&px[i..i + 3]) {
                assert!(
                    (*expected - *b as i32).abs() <= 1,
                    "expected {expected}, actual {b}, channels {:?}",
                    &px[i..i + 3]
                );
            }
        });
        let mut no_image = s.clone();
        no_image.background = false;
        no_image.transparency = 82;
        no_image.blur = 61;
        no_image.commit().unwrap();
        assert_eq!(Settings::load(), no_image);
        assert!(!has_background());
        let mut normal = s.clone();
        normal.startup = 1;
        normal.commit().unwrap();
        assert_eq!(launch_mode(), 1);
        Settings::default().commit().unwrap();
        assert_eq!(Settings::load(), Settings::default());
        fs::remove_file(file).unwrap();
        fs::remove_file(config_path().unwrap()).unwrap();
        unsafe {
            RegDeleteKeyW(HKEY_CURRENT_USER, wide(RUN).as_ptr());
        }
    }
}
