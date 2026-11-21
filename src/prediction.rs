use super::*;
use std::cell::RefCell;

struct Prediction {
    edit: H,
    reply_id: String,
    text: Option<&'static str>,
}

thread_local! {
    static DRAFT: RefCell<Option<Prediction>> = const { RefCell::new(None) };
}

fn follow_up(prompt: &str, reply: &str) -> Option<&'static str> {
    if reply.trim().is_empty() {
        return None;
    }
    let reply = reply.to_ascii_lowercase();
    let prompt = prompt.to_ascii_lowercase();
    Some(
        if reply.contains("tests failed") || reply.contains("failing tests") {
            "Investigate the failing tests and fix the cause."
        } else if reply.contains("tests passed") || reply.contains("test suite passed") {
            "Check for edge cases the current tests might miss."
        } else if reply.contains("tests were not run") || reply.contains("didn't run tests") {
            "Run the relevant tests and summarize the results."
        } else if reply.contains("~~~") || reply.contains("\x60\x60\x60") {
            "Show how to use this with a small example."
        } else if prompt.contains("compare") || prompt.contains("which is better") {
            "Summarize the main trade-offs in a table."
        } else if prompt.contains("summarize") || prompt.contains("summary") {
            "Give me the three most important takeaways."
        } else {
            "Show me a concrete example."
        },
    )
}

pub unsafe fn offer(edit: H, history: &History) {
    if !history.latest_turn_completed || GetWindowTextLengthW(edit) != 0 {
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
    if let Some(next) = follow_up(prompt, reply) {
        DRAFT.set(Some(Prediction {
            edit,
            reply_id: id.clone(),
            text: Some(next),
        }));
        InvalidateRect(edit, std::ptr::null(), 1);
    }
}

pub fn suggestion(edit: H) -> Option<&'static str> {
    DRAFT.with(|draft| {
        draft
            .borrow()
            .as_ref()
            .filter(|prediction| prediction.edit == edit)
            .and_then(|prediction| prediction.text)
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
    let value = wide(suggestion);
    SendMessageW(edit, EM_REPLACESEL, 1, value.as_ptr() as isize);
    true
}

#[cfg(test)]
#[test]
fn prediction_stays_out_of_the_draft_until_accepted() {
    unsafe {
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
            suggestion(edit),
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
