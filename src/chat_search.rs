use super::*;

#[derive(Clone)]
pub struct Hit {
    pub item: String,
    pub snippet: String,
    pub occurrence: usize,
}

pub fn excerpt(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(240)
        .collect()
}

pub fn hits(response: &Value) -> Vec<Hit> {
    let mut counts = HashMap::new();
    entries(&response["data"])
        .filter_map(|entry| {
            let item = entry["itemId"].as_str().filter(|id| !id.is_empty())?;
            let occurrence = counts.entry(item).or_insert(0);
            let hit = Hit {
                item: item.into(),
                snippet: excerpt(strv(entry, "snippet")),
                occurrence: *occurrence,
            };
            *occurrence += 1;
            Some(hit)
        })
        .collect()
}

impl App {
    pub fn open_sidebar_hit(&mut self, row: isize) {
        if let Some(index) = order::search_hit_index(row) {
            if let Some(hit) = self.search_occurrences.get(index).cloned() {
                self.jump_to_search_hit(hit);
            }
            return;
        }
        let Some((id, _)) = self.rows.get(row as usize).cloned() else {
            return;
        };
        let query = text(self.search).trim().to_owned();
        self.select(id.clone());
        if self.online && !query.is_empty() && self.remote_matches.contains_key(&id) {
            let epoch = self.history_epoch;
            self.req(
                Pending::SearchOccurrences(id.clone(), query.clone(), epoch),
                "thread/searchOccurrences",
                json!({"threadId":id,"searchTerm":query,"limit":50}),
            );
        }
    }

    pub fn jump_to_search_hit(&mut self, hit: Hit) {
        self.search_jump = Some(hit);
        self.prepare_search_jump(true);
    }

    pub fn prepare_search_jump(&mut self, load_older: bool) {
        if self.loading {
            return;
        }
        let Some(hit) = &self.search_jump else {
            return;
        };
        if let Some(index) = self
            .history
            .messages
            .iter()
            .position(|message| message.0 == hit.item)
        {
            self.history.shown = self.history.shown.max(self.history.messages.len() - index);
            self.diff_mode = false;
            self.scroll_to_end = false;
            self.dirty = true;
        } else if load_older && self.history.older_cursor.is_some() {
            let epoch = self.history_epoch;
            if !self.pending.values().any(|p| matches!(p, Pending::SearchHistory(id, e) if id == &self.selected && *e == epoch)) {
                self.req(
                    Pending::SearchHistory(self.selected.clone(), epoch),
                    "thread/read",
                    json!({"threadId":self.selected,"includeTurns":true}),
                );
            }
        } else {
            self.search_jump = None;
            self.info("Matching message unavailable");
        }
    }

    pub fn load_search_history(&mut self, thread: &Value) {
        let mut earlier = History::load(thread);
        if let Some((id, ..)) = self.history.messages.first() {
            if let Some(boundary) = earlier.messages.iter().position(|message| &message.0 == id) {
                earlier.messages.truncate(boundary);
            }
        }
        let existing: std::collections::HashSet<_> = self
            .history
            .messages
            .iter()
            .map(|message| message.0.as_str())
            .collect();
        earlier
            .messages
            .retain(|message| !existing.contains(message.0.as_str()));
        earlier.patches.retain(|patch| {
            !self
                .history
                .patches
                .iter()
                .any(|current| current.0 == patch.0)
        });
        self.history.prepend(earlier);
        self.dirty = true;
        self.prepare_search_jump(false);
    }
}

#[test]
fn occurrence_rows_preserve_message_identity_and_repeat_order() {
    let found = hits(&json!({"data":[
        {"itemId":"first","snippet":"A line\n with text."},
        {"itemId":"second","snippet":"Another line"},
        {"itemId":"first","snippet":"Another match in the first message"}
    ]}));
    assert_eq!(
        (&*found[0].item, &*found[0].snippet, found[0].occurrence),
        ("first", "A line with text.", 0)
    );
    assert_eq!((&*found[2].item, found[2].occurrence), ("first", 1));
}
