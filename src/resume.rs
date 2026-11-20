use crate::{paths, schedule};
use serde_json::{json, Value};
use std::{collections::HashMap, fs, io, path::Path};

#[derive(Clone)]
pub struct Bookmark {
    pub chat: String,
    pub first: String,
    pub last: String,
    pub character: isize,
}

#[derive(Default)]
pub struct Snapshot {
    pub drafts: HashMap<String, String>,
    pub extras: Value,
    pub bookmark: Option<Bookmark>,
    pub sidebar_collapsed: bool,
}

fn bookmark(value: &Value) -> Option<Bookmark> {
    Some(Bookmark {
        chat: value["chat"]
            .as_str()
            .filter(|id| schedule::valid_id(id))?
            .into(),
        first: value["first"].as_str().filter(|id| !id.is_empty())?.into(),
        last: value["last"].as_str().filter(|id| !id.is_empty())?.into(),
        character: isize::try_from(value["character"].as_u64()?).ok()?,
    })
}

pub fn load(file: &Path) -> Snapshot {
    let Some(mut value) = fs::read(file)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .filter(Value::is_object)
    else {
        return Snapshot::default();
    };
    let drafts = value["drafts"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(chat, draft)| {
            let draft = draft.as_str()?;
            (chat.is_empty() || schedule::valid_id(chat)).then(|| (chat.clone(), draft.to_owned()))
        })
        .collect();
    Snapshot {
        drafts,
        extras: value.get_mut("extras").map(Value::take).unwrap_or_default(),
        bookmark: bookmark(&value["bookmark"]),
        sidebar_collapsed: value["sidebarCollapsed"] == true,
    }
}

pub fn save(
    file: &Path,
    drafts: &HashMap<String, String>,
    extras: Value,
    bookmark: Option<Bookmark>,
    sidebar_collapsed: bool,
) -> io::Result<()> {
    let bookmark = bookmark.map(|saved| {
        json!({
            "chat": saved.chat,
            "first": saved.first,
            "last": saved.last,
            "character": saved.character,
        })
    });
    paths::write_json(
        file,
        &json!({"drafts": drafts, "extras": extras, "bookmark": bookmark, "sidebarCollapsed": sidebar_collapsed}),
    )
}
