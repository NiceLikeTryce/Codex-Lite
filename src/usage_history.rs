use super::*;
use std::{
    collections::BTreeMap,
    fs::File,
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    path::PathBuf,
};

const PER_CHAT: u64 = 6 * 1024 * 1024;
const TOTAL_READ: u64 = 48 * 1024 * 1024;

#[derive(Default)]
pub struct LocalHistory {
    pub buckets: Vec<(i64, [String; 3], u64)>,
    pub read_chats: usize,
    pub truncated: bool,
}

pub fn read(paths: Vec<PathBuf>) -> LocalHistory {
    let mut result = LocalHistory::default();
    let home = std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("USERPROFILE").map(|profile| PathBuf::from(profile).join(".codex"))
        });
    let Some(home) = home else { return result };
    let roots: Vec<_> = ["sessions", "archived_sessions"]
        .iter()
        .filter_map(|name| home.join(name).canonicalize().ok())
        .collect();
    let mut total = TOTAL_READ;
    let mut seen = std::collections::HashSet::new();
    let mut buckets = BTreeMap::<(i64, [String; 3]), u64>::new();
    let mut line = Vec::new();
    for path in paths {
        if total == 0 {
            result.truncated = true;
            break;
        }
        let Ok(path) = path.canonicalize() else {
            continue;
        };
        if path.extension().and_then(|ext| ext.to_str()) != Some("jsonl")
            || !roots.iter().any(|root| path.starts_with(root))
            || !seen.insert(path.clone())
        {
            continue;
        }
        let Ok(mut file) = File::open(&path) else {
            continue;
        };
        let Ok(metadata) = file.metadata() else {
            continue;
        };
        let length = metadata.len().min(total).min(PER_CHAT);
        let skip = metadata.len().saturating_sub(length);
        if skip != 0 {
            result.truncated = true;
            if file.seek(SeekFrom::Start(skip)).is_err() {
                continue;
            }
        }
        total -= length;
        let mut reader = BufReader::new(file.take(length));
        if skip != 0 && reader.read_until(b'\n', &mut line).is_err() {
            continue;
        }
        if accumulate(&mut reader, &mut line, &mut buckets) {
            result.read_chats += 1;
        }
        // Large conversation lines sometimes contain attachments. Reuse a small buffer.
        if line.capacity() > 256 * 1024 {
            line = Vec::new();
        }
    }
    result.buckets = buckets
        .into_iter()
        .map(|((day, group), tokens)| (day, group, tokens))
        .collect();
    result
}

fn field(context: &Value, names: &[&str], fallback: &str) -> String {
    names
        .iter()
        .find_map(|key| context[*key].as_str().filter(|value| !value.is_empty()))
        .unwrap_or(fallback)
        .chars()
        .take(80)
        .collect()
}

fn accumulate(
    reader: &mut impl BufRead,
    line: &mut Vec<u8>,
    counts: &mut BTreeMap<(i64, [String; 3]), u64>,
) -> bool {
    let mut group = None;
    let mut previous = None::<u64>;
    let mut found = false;
    loop {
        line.clear();
        if reader.read_until(b'\n', line).unwrap_or(0) == 0 {
            break;
        }
        if line.len() > 160 * 1024
            || !(contains(line, b"turn_context") || contains(line, b"token_count"))
        {
            continue;
        }
        let Ok(event) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        let payload = &event["payload"];
        if event["type"] == "turn_context" {
            group = Some([
                field(payload, &["model"], "Unattributed model"),
                field(
                    payload,
                    &["effort", "reasoning_effort"],
                    "Unspecified effort",
                ),
                field(payload, &["service_tier", "speed"], "Unspecified speed"),
            ]);
        } else if event["type"] == "event_msg" && payload["type"] == "token_count" {
            let info = &payload["info"];
            let Some(total) = info["total_token_usage"]["total_tokens"].as_u64() else {
                continue;
            };
            let last = info["last_token_usage"]["total_tokens"]
                .as_u64()
                .unwrap_or(0);
            let tokens = previous
                .filter(|prior| *prior <= total)
                .map_or(last.min(total), |prior| total - prior);
            previous = Some(total);
            let day = event["timestamp"]
                .as_str()
                .and_then(|text| text.get(..10))
                .and_then(usage_page::utc_day);
            if let (Some(day), Some(group)) = (day, &group) {
                if tokens != 0 {
                    let value = counts.entry((day, group.clone())).or_default();
                    *value = value.saturating_add(tokens);
                    found = true;
                }
            }
        }
    }
    found
}

fn contains(data: &[u8], needle: &[u8]) -> bool {
    data.windows(needle.len()).any(|part| part == needle)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn token_totals_are_counted_once_and_split_by_model() {
        let context = |model| json!({"type":"turn_context","payload":{"model":model}});
        let usage = |total, last| {
            json!({"type":"event_msg","timestamp":"2026-11-18T10:00:00Z","payload":{
                "type":"token_count","info":{"total_token_usage":{"total_tokens":total},"last_token_usage":{"total_tokens":last}}
            }})
        };
        let text = [
            context("a"),
            usage(110, 10),
            usage(110, 10),
            context("b"),
            usage(121, 11),
        ]
        .iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join("\n");
        let mut totals = BTreeMap::new();
        assert!(accumulate(
            &mut text.as_bytes(),
            &mut Vec::new(),
            &mut totals
        ));
        assert_eq!(totals.into_values().collect::<Vec<_>>(), [10, 11]);
    }
}
