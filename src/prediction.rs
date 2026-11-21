use super::*;
use std::{cell::RefCell, rc::Rc};

struct Prediction {
    edit: H,
    reply_id: String,
    text: Option<Rc<str>>,
}

thread_local! {
    static DRAFT: RefCell<Option<Prediction>> = const { RefCell::new(None) };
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
    reply
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.starts_with("\x60\x60\x60") || line.starts_with("~~~") {
                inside_code = !inside_code;
                return None;
            }
            if inside_code || line.len() > 512 {
                return None;
            }
            let line = line
                .trim()
                .trim_start_matches(['-', '*', '#', ' '])
                .replace("**", "");
            let lowered = line.to_ascii_lowercase();
            let prefix = [
                "next step: ",
                "next, ",
                "if you want, i can ",
                "i can also ",
            ]
            .into_iter()
            .find(|prefix| lowered.starts_with(prefix))?;
            let content = line[prefix.len()..].trim().trim_end_matches('.');
            if !(16..=152).contains(&content.chars().count())
                || content.contains(['?', '<', '>'])
                || !ACTIONS.iter().any(|verb| {
                    lowered[prefix.len()..]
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
        .last()
}

fn follow_up(prompt: &str, reply: &str) -> Option<Rc<str>> {
    if reply.trim().is_empty() {
        return None;
    }
    if let Some(step) = explicit_next_step(reply) {
        return Some(step.into());
    }
    let reply =
        reply[reply.ceil_char_boundary(reply.len().saturating_sub(16_384))..].to_ascii_lowercase();
    let prompt = prompt[..prompt.floor_char_boundary(prompt.len().min(4096))].to_ascii_lowercase();
    let prediction = if reply.contains("tests failed") || reply.contains("failing tests") {
        "Investigate the failing tests and fix the cause."
    } else if reply.contains("tests passed")
        || reply.contains("test suite passed")
        || (reply.contains("tests") && reply.contains("passed") && reply.contains("enabled"))
    {
        "Check for edge cases the current tests might miss."
    } else if reply.contains("tests were not run") || reply.contains("didn't run tests") {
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
        .find(|(_, speaker, _)| speaker == "You")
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
    clear(edit);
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
        DestroyWindow(parent);
    }
}
