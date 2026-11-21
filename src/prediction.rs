use super::*;
use pulldown_cmark::{Event, Parser, Tag};
use std::{cell::RefCell, collections::VecDeque, rc::Rc};

struct Prediction {
    edit: H,
    reply_id: String,
    text: Option<Rc<str>>,
}

thread_local! {
    static DRAFT: RefCell<Option<Prediction>> = const { RefCell::new(None) };
    static DISMISSED: RefCell<VecDeque<String>> = const { RefCell::new(VecDeque::new()) };
}

fn explicit_next_step(reply: &str) -> Option<String> {
    const ACTIONS: &[&str] = &[
        "add",
        "back up",
        "check",
        "compare",
        "document",
        "fix",
        "measure",
        "reproduce",
        "review",
        "run",
        "show",
        "test",
        "update",
        "verify",
    ];
    let mut inside_code = false;
    let mut next_section = false;
    reply.lines().find_map(|line| {
        let line = line.trim();
        if line.starts_with("\x60\x60\x60") || line.starts_with("~~~") {
            inside_code = !inside_code;
            return None;
        }
        if inside_code || line.len() > 512 {
            return None;
        }
        let raw = line
            .trim_start_matches(['-', '*', '#', ' '])
            .replace("**", "");
        let raw = raw.trim();
        let lower = raw.to_ascii_lowercase();
        if matches!(
            lower.trim_end_matches(':'),
            "next step" | "next steps" | "follow-up" | "follow-ups"
        ) {
            next_section = true;
            return None;
        }
        if line.starts_with('#')
            || (!line.is_empty()
                && !line.starts_with(['-', '*'])
                && !line.as_bytes()[0].is_ascii_digit())
        {
            next_section = false;
        }
        let prefix = [
            "next step: ",
            "next, ",
            "the next step is to ",
            "you can ",
            "you could ",
            "if you want, i can ",
            "i can also ",
        ]
        .into_iter()
        .find(|prefix| lower.starts_with(prefix));
        let content = if let Some(prefix) = prefix {
            &raw[prefix.len()..]
        } else if next_section {
            raw.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.' || c == ')')
        } else {
            return None;
        };
        let content = content
            .trim()
            .trim_start_matches("[ ] ")
            .trim_end_matches('.');
        let lower_content = content.to_ascii_lowercase();
        if !(16..=152).contains(&content.chars().count())
            || content.contains(['?', '<', '>'])
            || !ACTIONS.iter().any(|verb| {
                lower_content
                    .strip_prefix(verb)
                    .is_some_and(|rest| rest.starts_with(' '))
            })
        {
            return None;
        }
        let mut chars = content.chars();
        let first = chars.next()?.to_ascii_uppercase();
        Some(format!("{first}{}.", chars.as_str()))
    })
}

fn mentioned_source(reply: &str) -> Option<String> {
    Parser::new(reply).find_map(|event| {
        let candidate = match event {
            Event::Code(path) => path,
            Event::Start(Tag::Link { dest_url, .. }) => dest_url,
            _ => return None,
        };
        let path = candidate.trim().split(':').next()?;
        let path = path.strip_prefix("./").unwrap_or(path);
        if path.len() > 90
            || !path
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || "/_.-".contains(ch))
            || path.starts_with('/')
            || path.split('/').any(|part| part == ".." || part.is_empty())
            || !matches!(
                path.rsplit_once('.')?.1,
                "rs" | "py"
                    | "js"
                    | "ts"
                    | "tsx"
                    | "go"
                    | "cpp"
                    | "c"
                    | "cs"
                    | "java"
                    | "lua"
                    | "ps1"
            )
        {
            return None;
        }
        Some(path.to_owned())
    })
}

fn follow_up(prompt: &str, reply: &str) -> Option<Rc<str>> {
    if reply.trim().is_empty() {
        return None;
    }
    if let Some(step) = explicit_next_step(reply) {
        return Some(step.into());
    }
    let source = || mentioned_source(&reply[..reply.floor_char_boundary(reply.len().min(16_384))]);
    let reply =
        reply[reply.ceil_char_boundary(reply.len().saturating_sub(16_384))..].to_ascii_lowercase();
    let prompt = prompt[..prompt.floor_char_boundary(prompt.len().min(4096))].to_ascii_lowercase();
    let prediction = if reply.contains("tests failed") || reply.contains("failing tests") {
        "Investigate the failing tests and fix the cause."
    } else if reply.contains("tests passed")
        || reply.contains("test suite passed")
        || (reply.contains("tests") && reply.contains("passed") && reply.contains("enabled"))
    {
        if let Some(source) = source() {
            return Some(format!("Review `{source}` for edge cases the tests might miss.").into());
        }
        "Check for edge cases the current tests might miss."
    } else if reply.contains("tests were not run") || reply.contains("didn't run tests") {
        if let Some(source) = source() {
            return Some(format!("Run the tests for `{source}` and summarize the results.").into());
        }
        "Run the relevant tests and summarize the results."
    } else if reply.contains("~~~") || reply.contains("\x60\x60\x60") {
        "Show how to use this with a small example."
    } else if prompt.contains("compare") || prompt.contains("which is better") {
        "Summarize the main trade-offs in a table."
    } else if prompt.contains("summarize") || prompt.contains("summary") {
        "Give me the three most important takeaways."
    } else if prompt.contains("explain") || prompt.starts_with("how does ") {
        "Walk me through a practical example."
    } else {
        return None;
    };
    Some(prediction.into())
}

pub unsafe fn offer(edit: H, history: &History) {
    if !theme::client(|client| client.show_predictions)
        || !history.latest_turn_completed
        || GetWindowTextLengthW(edit) != 0
    {
        clear(edit);
        return;
    }
    let mut messages = history.messages.iter().rev();
    let Some((id, speaker, reply)) = messages.find(|(_, speaker, body)| {
        speaker == "You" || (speaker == "Codex" && !body.trim().is_empty())
    }) else {
        return;
    };
    if speaker != "Codex"
        || history.has_open_questions(id)
        || DISMISSED.with(|dismissed| dismissed.borrow().contains(id))
        || DRAFT.with(|draft| {
            draft
                .borrow()
                .as_ref()
                .is_some_and(|previous| previous.edit == edit && previous.reply_id == *id)
        })
    {
        return;
    }
    let prompt = messages
        .take(12)
        .find(|(_, speaker, text)| {
            speaker == "You"
                && !matches!(
                    text.trim()
                        .trim_end_matches(['.', '!', '?'])
                        .to_ascii_lowercase()
                        .as_str(),
                    "yes" | "ok" | "okay" | "do it" | "go ahead" | "continue" | "please continue"
                )
        })
        .map_or("", |(_, _, prompt)| prompt);
    DRAFT.set(Some(Prediction {
        edit,
        reply_id: id.clone(),
        text: follow_up(prompt, reply),
    }));
    InvalidateRect(edit, std::ptr::null(), 1);
}

pub fn suggestion(edit: H) -> Option<Rc<str>> {
    DRAFT.with(|draft| {
        draft
            .borrow()
            .as_ref()
            .filter(|prediction| prediction.edit == edit)
            .and_then(|prediction| prediction.text.clone())
    })
}

pub unsafe fn clear(edit: H) {
    if suggestion(edit).is_some() {
        DRAFT.with(|draft| {
            if let Some(prediction) = draft.borrow_mut().as_mut() {
                prediction.text = None;
            }
        });
        InvalidateRect(edit, std::ptr::null(), 1);
    }
}

pub unsafe fn dismiss(edit: H) {
    let id = DRAFT.with(|draft| {
        draft
            .borrow()
            .as_ref()
            .filter(|draft| draft.edit == edit && draft.text.is_some())
            .map(|draft| draft.reply_id.clone())
    });
    if let Some(id) = id {
        DISMISSED.with(|dismissed| {
            let mut dismissed = dismissed.borrow_mut();
            dismissed.push_front(id);
            dismissed.truncate(32);
        });
    }
    clear(edit);
}

pub unsafe fn forget(edit: H) {
    clear(edit);
    if DRAFT.with(|draft| {
        draft
            .borrow()
            .as_ref()
            .is_some_and(|prediction| prediction.edit == edit)
    }) {
        DRAFT.set(None);
    }
}

pub unsafe fn accept(edit: H) -> bool {
    let Some(suggestion) = suggestion(edit) else {
        return false;
    };
    if GetWindowTextLengthW(edit) != 0 {
        clear(edit);
        return false;
    }
    dismiss(edit);
    let value = wide(&suggestion);
    SendMessageW(edit, EM_REPLACESEL, 1, value.as_ptr() as isize);
    true
}

#[cfg(test)]
#[test]
fn prediction_stays_out_of_the_draft_until_accepted() {
    unsafe {
        assert_eq!(
            follow_up(
                "Fix the upload timeout.",
                "Fixed the retry loop.\n\n**Next step:** Add a fixture for slow uploads."
            )
            .as_deref(),
            Some("Add a fixture for slow uploads.")
        );
        assert!(follow_up("Thanks!", "Glad I could help.").is_none());
        assert_eq!(
            follow_up("Fix the upload timeout.", "## Next steps\n\n- Verify the timeout on a slow connection.\n- Review the remaining cases.").as_deref(),
            Some("Verify the timeout on a slow connection.")
        );
        assert_eq!(
            follow_up(
                "Fix the upload timeout.",
                "Updated [the worker](src/worker.rs:45). Tests passed."
            )
            .as_deref(),
            Some("Review `src/worker.rs` for edge cases the tests might miss.")
        );
        let parent = CreateWindowExW(
            0,
            wide("STATIC").as_ptr(),
            std::ptr::null(),
            WS_POPUP,
            0,
            0,
            450,
            110,
            0,
            0,
            GetModuleHandleW(std::ptr::null()),
            std::ptr::null(),
        );
        let edit = control(
            parent,
            "EDIT",
            "",
            ES_MULTILINE as u32,
            INPUT_ID,
            GetStockObject(DEFAULT_GUI_FONT),
        );
        assert_ne!(edit, 0);
        MoveWindow(edit, 0, 0, 430, 105, 0);
        appearance::install_composer_hint(edit);
        appearance::format_composer(edit);
        let mut history = History::load(&json!({"turns":[{"status":"completed","items":[
            {"type":"userMessage","id":"request","content":[{"type":"text","text":"Compare two approaches."}]},
            {"type":"agentMessage","id":"reply","phase":"final_answer","text":"Use the first design."}
        ]}]}));
        history.update("activity", "", "", false);
        offer(edit, &history);
        assert_eq!(text(edit), "");
        assert_eq!(
            suggestion(edit).as_deref(),
            Some("Summarize the main trade-offs in a table.")
        );
        let screen = GetDC(edit);
        let memory = CreateCompatibleDC(screen);
        let bitmap = CreateCompatibleBitmap(screen, 430, 105);
        let previous = SelectObject(memory, bitmap);
        SendMessageW(edit, WM_PRINTCLIENT, memory as usize, PRF_CLIENT as isize);
        let badge = appearance::highlight_color(appearance::COMPOSER, 10);
        assert!((0..35).any(|y| (370..430).any(|x| GetPixel(memory, x, y) == badge)));
        SelectObject(memory, previous);
        DeleteObject(bitmap);
        DeleteDC(memory);
        ReleaseDC(edit, screen);
        assert!(accept(edit));
        assert_eq!(text(edit), "Summarize the main trade-offs in a table.");
        assert!(!accept(edit));
        set(edit, "");
        offer(edit, &history);
        assert!(suggestion(edit).is_none());
        forget(edit);
        offer(edit, &history);
        assert!(suggestion(edit).is_none());
        DestroyWindow(parent);
    }
}
