use super::*;
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Visibility {
    overrides: BTreeMap<String, bool>,
}

impl Visibility {
    fn default_visible(key: &str) -> bool {
        !key.starts_with("gpt-5.6")
            && !matches!(
                key,
                "gpt-6-sol"
                    | "gpt-6.0-sol"
                    | "gpt-6.1-sol"
                    | "gpt-6-astra"
                    | "gpt-6.0-astra"
                    | "gpt-6-luna"
                    | "gpt-6.0-luna"
            )
    }

    pub fn visible(&self, key: &str, default: &str) -> bool {
        key == default
            || self
                .overrides
                .get(key)
                .copied()
                .unwrap_or_else(|| Self::default_visible(key))
    }

    pub fn set(&mut self, key: &str, visible: bool) {
        if visible == Self::default_visible(key) {
            self.overrides.remove(key);
        } else {
            self.overrides.insert(key.into(), visible);
        }
    }

    pub fn read(data: &Value) -> Self {
        let overrides = data
            .as_object()
            .into_iter()
            .flat_map(|map| map.iter())
            .filter_map(|(key, value)| Some((key.clone(), value.as_bool()?)))
            .collect();
        Self { overrides }
    }

    pub fn stored(&self) -> Value {
        json!(self.overrides)
    }
}

#[derive(Clone, Default, Debug, PartialEq)]
pub struct Choice {
    pub model: String,
    pub effort: String,
}
impl Choice {
    pub fn new_chat() -> Self {
        let prefs = theme::current().general;
        Self {
            model: prefs.selected_model().to_owned(),
            effort: prefs.selected_effort().to_owned(),
        }
    }
    pub fn from_thread(thread: &Value) -> Self {
        Self {
            model: strv(thread, "model").into(),
            effort: strv(thread, "reasoningEffort").into(),
        }
    }
    pub fn apply(&self, params: &mut Value) {
        if !self.model.is_empty() {
            params["model"] = json!(self.model);
        }
        if !self.effort.is_empty() {
            params["effort"] = json!(self.effort);
        }
    }
    fn path(id: &str) -> std::io::Result<std::path::PathBuf> {
        if id.is_empty()
            || id.len() > 100
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "Invalid chat ID",
            ));
        }
        Ok(paths::chat_settings()?.join(format!("{id}.json")))
    }
    pub fn workspace(id: &str) -> Option<String> {
        std::fs::read_to_string(Self::path(id).ok()?.with_extension("cwd")).ok()
    }
    pub fn save_workspace(id: &str, path: &str) -> std::io::Result<()> {
        let dest = Self::path(id)?.with_extension("cwd");
        std::fs::create_dir_all(dest.parent().unwrap())?;
        let tmp = dest.with_extension(format!("cwd.{}.tmp", std::process::id()));
        std::fs::write(&tmp, path)?;
        std::fs::rename(tmp, dest)
    }
    pub fn load(id: &str) -> Option<Self> {
        let value: Value =
            serde_json::from_slice(&std::fs::read(Self::path(id).ok()?).ok()?).ok()?;
        Some(Self {
            model: value["model"].as_str()?.into(),
            effort: value["effort"].as_str()?.into(),
        })
    }
    pub fn save(&self, id: &str) -> std::io::Result<()> {
        let dest = Self::path(id)?;
        std::fs::create_dir_all(dest.parent().unwrap())?;
        let temp = dest.with_extension(format!("{}.tmp", std::process::id()));
        std::fs::write(
            &temp,
            json!({"model":self.model,"effort":self.effort}).to_string(),
        )?;
        std::fs::rename(temp, dest)
    }
}
#[derive(Clone)]
pub struct Model {
    pub key: String,
    pub name: String,
    pub efforts: Vec<String>,
    pub default_effort: String,
    pub default_model: bool,
}
impl Model {
    pub fn parse(v: &Value) -> Option<Self> {
        let key = v["model"].as_str()?;
        if key.is_empty() || v["hidden"] == true {
            return None;
        }
        const HIGHEST_FIRST: [&str; 8] = [
            "ultra", "max", "xhigh", "high", "medium", "low", "minimal", "none",
        ];
        let mut efforts: Vec<_> = entries(&v["supportedReasoningEfforts"])
            .filter_map(|e| e["reasoningEffort"].as_str().map(String::from))
            .collect();
        efforts.sort_by_key(|effort| {
            HIGHEST_FIRST
                .iter()
                .position(|known| *known == effort.as_str())
                .unwrap_or(HIGHEST_FIRST.len())
        });
        Some(Self {
            key: key.into(),
            name: v["displayName"].as_str().unwrap_or(key).into(),
            efforts,
            default_effort: strv(v, "defaultReasoningEffort").into(),
            default_model: v["isDefault"] == true,
        })
    }
}

pub(super) fn extend_catalog(models: &mut Vec<Model>, data: &Value) {
    for model in entries(data).filter_map(Model::parse) {
        if !models.iter().any(|current| current.key == model.key) {
            models.push(model);
        }
    }
}

#[test]
fn catalog_keeps_one_row_for_each_model_key() {
    let mut models = Vec::new();
    extend_catalog(&mut models, &json!([{"model":"gemini-4-hydrogen","displayName":"Gemini 4 Hydrogen"}]));
    extend_catalog(&mut models, &json!([{"model":"gemini-4-hydrogen"}, {"model":"gemini-3.8-flash"}]));
    assert_eq!(models.iter().map(|model| model.key.as_str()).collect::<Vec<_>>(),
        ["gemini-4-hydrogen", "gemini-3.8-flash"]);
    assert_eq!(models[0].name, "Gemini 4 Hydrogen");
}

#[test]
fn picker_ranks_only_supported_efforts_highest_first() {
    let supported = ["low", "xhigh", "minimal", "future", "ultra", "high", "none", "max"];
    let model = Model::parse(&json!({
        "model": "fixture",
        "supportedReasoningEfforts": supported.map(|effort| json!({"reasoningEffort": effort})),
        "defaultReasoningEffort": "high"
    }))
    .unwrap();
    assert_eq!(model.efforts, ["ultra", "max", "xhigh", "high", "low", "minimal", "none", "future"]);
    assert_eq!(model.default_effort, "high");
}

fn strength_order(id: &str) -> (u8, std::cmp::Reverse<[u32; 3]>) {
    let mut parts = id.strip_prefix("gpt-").unwrap_or("").split('-');
    let mut version = [0; 3];
    if let Some(number) = parts.next() {
        for (target, part) in version.iter_mut().zip(number.split('.')) {
            *target = part.parse().unwrap_or_default();
        }
    }
    let family = parts.next().unwrap_or_default();
    let family = if let Ok(minor) = family.parse::<u32>() {
        version[1] = minor;
        parts.next().unwrap_or_default()
    } else {
        family
    };
    let tier = match family {
        "astra" => 0,
        "sol" => 1,
        "terra" => 2,
        "luna" => 3,
        _ => return (4, std::cmp::Reverse([0; 3])),
    };
    (tier, std::cmp::Reverse(version))
}

pub(super) fn rank_catalog(catalog: &mut [Model]) {
    catalog.sort_by_cached_key(|model| strength_order(&model.key));
}

#[test]
fn model_order_uses_family_and_sorts_new_versions_first() {
    let mut ids = ["gpt-6-luna", "gpt-6.2-sol", "gpt-6.1-terra", "gpt-7-codex", "gpt-6.0-astra", "gpt-6.4-astra", "gpt-6-10-sol"];
    ids.sort_by_cached_key(|key| strength_order(key));
    assert_eq!(ids, ["gpt-6.4-astra", "gpt-6.0-astra", "gpt-6-10-sol", "gpt-6.2-sol", "gpt-6.1-terra", "gpt-6-luna", "gpt-7-codex"]);
}
pub(super) fn effort_title(s: &str) -> String {
    match s {
        "xhigh" => "Extra high".into(),
        "ultra" => "Ultra".into(),
        _ => {
            let mut c = s.chars();
            c.next()
                .map(|v| v.to_uppercase().collect::<String>() + c.as_str())
                .unwrap_or_default()
        }
    }
}
impl App {
    pub(super) fn effective_model(&self) -> Option<&Model> {
        let key = if self.choice.model.is_empty() {
            if self.inherited.model.is_empty() {
                &self.defaults.model
            } else {
                &self.inherited.model
            }
        } else {
            &self.choice.model
        };
        if key.is_empty() {
            self.catalog.iter().find(|m| m.default_model)
        } else {
            self.catalog.iter().find(|m| &m.key == key)
        }
    }
    fn effective_effort(&self) -> &str {
        if !self.choice.effort.is_empty() {
            return &self.choice.effort;
        }
        if self.choice.model.is_empty() {
            if !self.inherited.effort.is_empty() {
                return &self.inherited.effort;
            }
            if !self.defaults.effort.is_empty() {
                return &self.defaults.effort;
            }
        }
        self.effective_model()
            .map_or("", |m| m.default_effort.as_str())
    }
    pub fn sync_pickers(&self) {
        if self.loading && self.pending.values().any(|request| matches!(
            request,
            Pending::Read(chat, epoch, _) if chat == &self.selected && *epoch == self.history_epoch
        )) {
            return;
        }
        let model = self
            .effective_model()
            .map(|m| m.name.as_str())
            .unwrap_or_else(|| {
                if self.choice.model.is_empty() {
                    "Model"
                } else {
                    &self.choice.model
                }
            });
        let effort = effort_title(self.effective_effort());
        let button = self.btn(MODEL);
        let label = if effort.is_empty() {
            model.to_owned()
        } else {
            format!("{model}  ·  {effort}")
        };
        if text(button) != label {
            set(button, &label);
            if self.server.antigravity {
                unsafe { PostMessageW(self.w, REFRESH_LIMITS, 0, 0); }
            }
        }
        unsafe {
            self.place_model_controls();
        }
    }
    pub unsafe fn pick_settings(&mut self) {
        if !self.can_edit_turn_options() || self.catalog.is_empty() {
            return;
        }
        let available = theme::general(|settings| {
            self.catalog
                .iter()
                .enumerate()
                .filter(|(_, model)| settings.visibility.visible(&model.key, settings.selected_model()))
                .map(|(index, _)| index)
                .collect::<Vec<_>>()
        });
        let first_effort = available.len() + 1;
        let efforts = self.visible_efforts();
        let result = chatmenu::themed_popup(
            self.w,
            self.btn(MODEL),
            TPM_BOTTOMALIGN | TPM_RIGHTALIGN,
            |menu| {
                let submenu = if efforts.is_empty() {
                    0
                } else {
                    CreatePopupMenu()
                };
                if submenu == 0 {
                    let message = if self.server.antigravity
                        && self.effective_model().is_some_and(|model| model.efforts.is_empty())
                    {
                        "Fixed reasoning level"
                    } else {
                        "No visible thinking strengths"
                    };
                    chatmenu::add_icon_row(
                        menu,
                        0,
                        message,
                        appearance::MenuIcon::Reasoning,
                        true,
                        0,
                    );
                } else {
                    for (i, effort) in efforts.iter().enumerate() {
                        let glyph = if self.effective_effort() == effort {
                            "✓"
                        } else {
                            ""
                        };
                        chatmenu::add_row(
                            submenu,
                            first_effort + i,
                            &effort_title(effort),
                            glyph,
                            false,
                            0,
                        );
                    }
                    chatmenu::add_upward_submenu(
                        menu,
                        "Reasoning effort",
                        appearance::MenuIcon::Reasoning,
                        submenu,
                    );
                }
                chatmenu::add_row(menu, 0, "", "", true, 0);
                if available.is_empty() {
                    chatmenu::add_row(
                        menu,
                        3103,
                        "No visible models · Settings › Models",
                        "",
                        true,
                        0,
                    );
                }
                let active_key = self.effective_model().map(|model| model.key.as_str());
                let primary = |model: &Model| {
                    model.key.starts_with("gemini-") || active_key == Some(model.key.as_str())
                };
                let more_models = if self.server.antigravity
                    && available.iter().any(|&index| !primary(&self.catalog[index]))
                {
                    CreatePopupMenu()
                } else {
                    0
                };
                for (i, &index) in available.iter().enumerate() {
                    let model = &self.catalog[index];
                    let active = active_key == Some(model.key.as_str());
                    let destination = if more_models != 0 && !primary(model) { more_models } else { menu };
                    chatmenu::add_row(
                        destination,
                        i + 1,
                        &model.name,
                        if active { "✓" } else { "" },
                        false,
                        0,
                    );
                }
                if more_models != 0 {
                    chatmenu::add_row(menu, 0, "More models", "", false, more_models);
                }
            },
        );
        if let Some(&index) = result.checked_sub(1).and_then(|row| available.get(row)) {
            self.choose_model(index);
        } else if let Some(effort) = result.checked_sub(first_effort).and_then(|row| efforts.get(row)) {
            self.choice.effort.clone_from(effort);
            self.save_picker();
        }
    }

    fn visible_efforts(&self) -> Vec<String> {
        let Some(model) = self.effective_model() else {
            return Vec::new();
        };
        theme::general(|settings| {
            model.efforts.iter()
                .filter(|effort| !settings.hidden_efforts.contains(*effort))
                .cloned()
                .collect()
        })
    }

    pub(super) fn choose_model(&mut self, index: usize) {
        let preferred = self.effective_effort().to_owned();
        let m = &self.catalog[index];
        self.choice.model = m.key.clone();
        self.choice.effort = if m.efforts.contains(&preferred) {
            preferred
        } else if m.efforts.iter().any(|e| e == "high") {
            "high".into()
        } else {
            m.default_effort.clone()
        };
        self.save_picker();
    }
    pub(super) fn save_picker(&mut self) {
        self.sync_pickers();
        if self.selected.is_empty() {
            self.new_choice = self.choice.clone();
        } else if let Err(e) = self.choice.save(&self.selected) {
            self.info(&format!("Could not save chat settings: {e}"));
        }
    }
    pub fn requested_permissions(&self) -> Option<&str> {
        if !self.extra.draft.permission.is_empty() {
            return Some(self.extra.draft.permission.as_str());
        }
        // Use only profiles advertised by the signed-in app server.
        let profile = theme::client(|settings| match settings.default_permissions {
            1 => Some(":read-only"),
            2 => Some(":workspace"),
            _ => None,
        })?;
        self.extra
            .permissions
            .iter()
            .any(|id| id == profile)
            .then_some(profile)
    }

    pub fn turn_params(&self) -> Value {
        let mut options = self.turn_options();
        options["input"] = prompt_input(&text(self.input), &self.extra.draft.items);
        options
    }

    pub(super) fn turn_options(&self) -> Value {
        let mut p = json!({"threadId":self.selected});
        if !self.workspace.is_empty() {
            p["cwd"] = json!(self.workspace);
        }
        let mut c = self.choice.clone();
        if !c.model.is_empty() && self.effective_model().is_none() {
            c = Choice::default();
        }
        if let Some(model) = self.effective_model() {
            if !model.efforts.contains(&c.effort) {
                c.effort = if c.model.is_empty() {
                    String::new()
                } else {
                    model.default_effort.clone()
                };
            }
        } else {
            c.effort.clear();
        }
        c.apply(&mut p);
        let d = &self.extra.draft;
        if let Some(profile) = self.requested_permissions() {
            p["permissions"] = json!(profile);
        }
        if d.set_plan {
            if let Some(m) = self.effective_model() {
                p["collaborationMode"] = json!({"mode":if d.plan{"plan"}else{"default"},"settings":{"model":m.key,"reasoning_effort":self.effective_effort(),"developer_instructions":null}});
            }
        }
        if Choice::workspace(&self.selected).is_some() {
            p["runtimeWorkspaceRoots"] = json!([self.workspace]);
        }
        p
    }
}

#[cfg(test)]
#[test]
fn model_visibility_hides_legacy_models_and_keeps_the_default() {
    let default = "gpt-6.2-sol";
    let mut visibility = Visibility::default();
    for key in [
        "gpt-5.6-sol",
        "gpt-5.6-terra",
        "gpt-5.6-luna",
        "gpt-6-sol",
        "gpt-6.1-sol",
        "gpt-6-astra",
        "gpt-6-luna",
    ] {
        assert!(!visibility.visible(key, default));
        visibility.set(key, true);
        assert!(visibility.visible(key, default));
    }
    assert!(visibility.visible("gpt-6.1-terra", default));
    visibility.set(default, false);
    assert!(visibility.visible(default, default));
    assert_eq!(Visibility::read(&visibility.stored()), visibility);
}

pub fn prompt_input(prompt: &str, attachments: &[(String, Value)]) -> Value {
    let mut input = Vec::with_capacity(attachments.len() + 1);
    if !prompt.trim().is_empty() || attachments.is_empty() {
        input.push(json!({"type":"text","text":prompt,"text_elements":[]}));
    }
    input.extend(attachments.iter().map(|(_, item)| item.clone()));
    Value::Array(input)
}
