//! Local Windows spell checking for native multiline editors.
use super::*;
use std::{
    cell::OnceCell,
    ops::Range,
    sync::{
        mpsc::{self, Receiver, Sender, SyncSender, TryRecvError, TrySendError},
        OnceLock,
    },
};
use windows::{
    core::{w, PCWSTR, PWSTR},
    Win32::{
        Globalization::{
            GetUserDefaultLocaleName, ISpellChecker, ISpellCheckerFactory, SpellCheckerFactory,
        },
        System::Com::{
            CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
            COINIT_APARTMENTTHREADED,
        },
    },
};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};

const SUBCLASS: usize = 147;
const CHECK_TIMER: usize = 0x5350;
const CHECK_RESULT_TIMER: usize = 0x5351;
const MAX_CHECK_UNITS: usize = 12_000;

#[derive(Clone)]
struct Mark {
    range: Range<usize>,
    word: String,
}

struct CheckJob {
    data: Vec<u16>,
    offset: usize,
    reply: Sender<Vec<Mark>>,
}

static WORKER: OnceLock<Option<SyncSender<CheckJob>>> = OnceLock::new();

fn worker() -> Option<&'static SyncSender<CheckJob>> {
    WORKER
        .get_or_init(|| {
            let (tx, rx) = mpsc::sync_channel::<CheckJob>(1);
            std::thread::Builder::new()
                .name("codex-lite-spelling".into())
                .spawn(move || {
                    for job in rx {
                        let marks = unsafe { check(&job.data, job.offset) };
                        let _ = job.reply.send(marks);
                    }
                })
                .ok()
                .map(|_| tx)
        })
        .as_ref()
}

struct Engine {
    checker: Option<ISpellChecker>,
    uninitialize: bool,
}
impl Engine {
    unsafe fn new() -> Self {
        let initialized = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let checker = (|| {
            let factory: ISpellCheckerFactory =
                CoCreateInstance(&SpellCheckerFactory, None, CLSCTX_INPROC_SERVER).ok()?;
            let mut locale = [0u16; 85];
            let primary = if GetUserDefaultLocaleName(&mut locale) > 0 {
                factory.CreateSpellChecker(PCWSTR(locale.as_ptr())).ok()
            } else {
                None
            };
            primary.or_else(|| factory.CreateSpellChecker(w!("en-US")).ok())
        })();
        Self {
            checker,
            uninitialize: initialized,
        }
    }
}
impl Drop for Engine {
    fn drop(&mut self) {
        self.checker.take();
        if self.uninitialize {
            unsafe {
                CoUninitialize();
            }
        }
    }
}
thread_local! {
    static ENGINE: OnceCell<Engine> = const { OnceCell::new() };
    static MARKS: RefCell<HashMap<H, Vec<Mark>>> = RefCell::new(HashMap::new());
    static PENDING: RefCell<HashMap<H, Receiver<Vec<Mark>>>> = RefCell::new(HashMap::new());
}

pub unsafe fn install(edit: H) {
    if edit != 0 && SetWindowSubclass(edit, Some(procedure), SUBCLASS, 0) != 0 {
        SetTimer(edit, CHECK_TIMER, 310, None);
    }
}

unsafe fn check(units: &[u16], offset: usize) -> Vec<Mark> {
    if units.is_empty() {
        return Vec::new();
    }
    let mut input = units.to_vec();
    input.push(0);
    ENGINE.with(|engine| {
        let Some(checker) = engine.get_or_init(|| Engine::new()).checker.as_ref() else {
            return Vec::new();
        };
        let Ok(errors) = checker.Check(PCWSTR(input.as_ptr())) else {
            return Vec::new();
        };
        let mut result = Vec::new();
        while result.len() < 400 {
            let mut next = None;
            if errors.Next(&mut next).is_err() {
                break;
            }
            let Some(error) = next else {
                break;
            };
            let (Ok(start), Ok(length)) = (error.StartIndex(), error.Length()) else {
                continue;
            };
            let start = start as usize;
            let end = start.saturating_add(length as usize);
            if let Some(word) = units.get(start..end).filter(|word| !word.is_empty()) {
                result.push(Mark {
                    range: offset + start..offset + end,
                    word: String::from_utf16_lossy(word),
                });
            }
        }
        result
    })
}

unsafe fn suggestions(word: &str) -> Vec<String> {
    ENGINE.with(|engine| {
        let Some(checker) = engine.get_or_init(|| Engine::new()).checker.as_ref() else {
            return Vec::new();
        };
        let word = wide(word);
        let Ok(choices) = checker.Suggest(PCWSTR(word.as_ptr())) else {
            return Vec::new();
        };
        let mut result = Vec::new();
        while result.len() < 6 {
            let mut one = [PWSTR(std::ptr::null_mut())];
            if choices.Next(&mut one, None).is_err() || one[0].is_null() {
                break;
            }
            let choice = one[0].to_string().ok();
            CoTaskMemFree(Some(one[0].0.cast()));
            if let Some(choice) =
                choice.filter(|choice| !choice.is_empty() && !result.contains(choice))
            {
                result.push(choice);
            }
        }
        result
    })
}

unsafe fn edit_text(edit: H) -> Vec<u16> {
    let length = GetWindowTextLengthW(edit).max(0) as usize;
    let mut data = vec![0; length + 1];
    let read = GetWindowTextW(edit, data.as_mut_ptr(), data.len() as i32);
    data.truncate(read.max(0) as usize);
    data
}

unsafe fn line_height(edit: H, dc: HDC) -> i32 {
    let font = SendMessageW(edit, WM_GETFONT, 0, 0);
    let previous = SelectObject(dc, font);
    let mut metric: TEXTMETRICW = zeroed();
    GetTextMetricsW(dc, &mut metric);
    if previous != 0 {
        SelectObject(dc, previous);
    }
    metric.tmHeight.max(12)
}

unsafe fn refresh(edit: H) {
    let lines = SendMessageW(edit, EM_GETFIRSTVISIBLELINE, 0, 0).max(0);
    let start = SendMessageW(edit, EM_LINEINDEX, lines as usize, 0).max(0) as usize;
    let mut viewport: RECT = zeroed();
    SendMessageW(edit, EM_GETRECT, 0, &mut viewport as *mut _ as isize);
    let dc = GetDC(edit);
    let visible = ((viewport.bottom - viewport.top).max(0) / line_height(edit, dc) + 2) as usize;
    ReleaseDC(edit, dc);
    let end = SendMessageW(edit, EM_LINEINDEX, lines as usize + visible, 0);
    let data = edit_text(edit);
    let end = (if end < 0 { data.len() } else { end as usize }).min(start + MAX_CHECK_UNITS);
    let Some(visible) = data.get(start..end).filter(|slice| !slice.is_empty()) else {
        MARKS.with(|map| map.borrow_mut().remove(&edit));
        return;
    };
    let Some(worker) = worker() else { return };
    let (reply, result) = mpsc::channel();
    match worker.try_send(CheckJob {
        data: visible.to_vec(),
        offset: start,
        reply,
    }) {
        Ok(()) => {
            PENDING.with(|pending| pending.borrow_mut().insert(edit, result));
            SetTimer(edit, CHECK_RESULT_TIMER, 65, None);
        }
        Err(TrySendError::Full(_)) => {
            SetTimer(edit, CHECK_TIMER, 180, None);
        }
        Err(TrySendError::Disconnected(_)) => {}
    }
}

unsafe fn cancel_check(edit: H) {
    KillTimer(edit, CHECK_RESULT_TIMER);
    PENDING.with(|pending| pending.borrow_mut().remove(&edit));
}

unsafe fn receive_check(edit: H) {
    let result = PENDING.with(|pending| pending.borrow().get(&edit).map(Receiver::try_recv));
    if matches!(result, Some(Err(TryRecvError::Empty))) {
        return;
    }
    cancel_check(edit);
    if let Some(Ok(marks)) = result {
        MARKS.with(|map| map.borrow_mut().insert(edit, marks));
        InvalidateRect(edit, std::ptr::null(), 0);
    }
}

unsafe fn word_bounds(edit: H, dc: HDC, mark: &Mark, height: i32) -> Option<RECT> {
    let location = SendMessageW(edit, EM_POSFROMCHAR, mark.range.start, 0);
    if location == -1 {
        return None;
    }
    let left = location as i16 as i32;
    let top = (location >> 16) as i16 as i32;
    let font = SendMessageW(edit, WM_GETFONT, 0, 0);
    let old = SelectObject(dc, font);
    let units: Vec<_> = mark.word.encode_utf16().collect();
    let mut extent: SIZE = zeroed();
    GetTextExtentPoint32W(dc, units.as_ptr(), units.len() as i32, &mut extent);
    if old != 0 {
        SelectObject(dc, old);
    }
    Some(RECT {
        left,
        top,
        right: left + extent.cx,
        bottom: top + height,
    })
}

unsafe fn draw(edit: H, dc: HDC) {
    if dc == 0 || GetWindowLongPtrW(edit, GWL_STYLE) & WS_DISABLED as isize != 0 {
        return;
    }
    let mut viewport: RECT = zeroed();
    SendMessageW(edit, EM_GETRECT, 0, &mut viewport as *mut _ as isize);
    let height = line_height(edit, dc);
    let saved = SaveDC(dc);
    IntersectClipRect(
        dc,
        viewport.left,
        viewport.top,
        viewport.right,
        viewport.bottom,
    );
    let pen = CreatePen(PS_SOLID, 1, 218 | (61 << 8) | (68 << 16));
    let old = SelectObject(dc, pen);
    MARKS.with(|map| {
        if let Some(marks) = map.borrow().get(&edit) {
            for mark in marks {
                let Some(rect) = word_bounds(edit, dc, mark, height) else {
                    continue;
                };
                let y = rect.bottom - 2;
                if y < viewport.top || y >= viewport.bottom {
                    continue;
                }
                MoveToEx(dc, rect.left, y, std::ptr::null_mut());
                for (i, x) in ((rect.left + 2)..=rect.right).step_by(2).enumerate() {
                    LineTo(dc, x, y - (1 - (i as i32 & 1)));
                }
            }
        }
    });
    SelectObject(dc, old);
    DeleteObject(pen);
    RestoreDC(dc, saved);
}

unsafe fn context_menu(edit: H, coords: isize) -> bool {
    if !MARKS.with(|marks| marks.borrow().contains_key(&edit)) {
        refresh(edit);
    }
    let keyboard = coords == -1;
    let mut screen = POINT {
        x: coords as i16 as i32,
        y: (coords >> 16) as i16 as i32,
    };
    let mut point = screen;
    if !keyboard && ScreenToClient(edit, &mut point) == 0 {
        return false;
    }
    let caret = SendMessageW(edit, EM_GETSEL, 0, 0) as u16 as usize;
    let dc = GetDC(edit);
    let height = line_height(edit, dc);
    let mark = MARKS.with(|map| {
        let marks = map.borrow();
        marks
            .get(&edit)?
            .iter()
            .find(|mark| {
                if keyboard {
                    return mark.range.contains(&caret);
                }
                word_bounds(edit, dc, mark, height).is_some_and(|r| {
                    point.x >= r.left && point.x < r.right && point.y >= r.top && point.y < r.bottom
                })
            })
            .cloned()
    });
    if keyboard {
        if let Some(bounds) = mark
            .as_ref()
            .and_then(|mark| word_bounds(edit, dc, mark, height))
        {
            screen = POINT {
                x: bounds.left,
                y: bounds.bottom,
            };
            ClientToScreen(edit, &mut screen);
        }
    }
    ReleaseDC(edit, dc);
    let Some(mark) = mark else {
        return false;
    };
    let choices = suggestions(&mark.word);
    if choices.is_empty() {
        return false;
    }
    let owner = GetAncestor(edit, GA_ROOT);
    if owner == 0 {
        return false;
    }
    let font = SendMessageW(edit, WM_GETFONT, 0, 0);
    let choice = chatmenu::popup_at(owner, screen, font, 0, 160, |menu| {
        for (i, choice) in choices.iter().enumerate() {
            chatmenu::add_row(menu, i + 1, choice, "", false, 0);
        }
        chatmenu::add_row(menu, 20, "", "", true, 0);
        for (name, id) in [
            ("Undo", WM_UNDO),
            ("Cut", WM_CUT),
            ("Copy", WM_COPY),
            ("Paste", WM_PASTE),
            ("Select all", EM_SETSEL),
        ] {
            chatmenu::add_row(menu, id as usize, name, "", false, 0);
        }
    });
    if let Some(replacement) = choice.checked_sub(1).and_then(|i| choices.get(i)) {
        let data = edit_text(edit);
        if data
            .get(mark.range.clone())
            .is_some_and(|word| String::from_utf16_lossy(word) == mark.word)
        {
            SendMessageW(edit, EM_SETSEL, mark.range.start, mark.range.end as isize);
            SendMessageW(edit, EM_REPLACESEL, 1, wide(replacement).as_ptr() as isize);
        }
    } else if choice == EM_SETSEL as usize {
        SendMessageW(edit, EM_SETSEL, 0, -1);
    } else if [WM_UNDO, WM_CUT, WM_COPY, WM_PASTE].contains(&(choice as u32)) {
        SendMessageW(edit, choice as u32, 0, 0);
    }
    true
}

unsafe extern "system" fn procedure(
    edit: H,
    message: u32,
    w: usize,
    l: isize,
    id: usize,
    _: usize,
) -> isize {
    match message {
        WM_NCDESTROY => {
            KillTimer(edit, CHECK_TIMER);
            cancel_check(edit);
            MARKS.with(|map| map.borrow_mut().remove(&edit));
            RemoveWindowSubclass(edit, Some(procedure), id);
        }
        WM_TIMER if w == CHECK_TIMER => {
            KillTimer(edit, CHECK_TIMER);
            refresh(edit);
            return 0;
        }
        WM_TIMER if w == CHECK_RESULT_TIMER => {
            receive_check(edit);
            return 0;
        }
        WM_CONTEXTMENU => {
            if context_menu(edit, l) {
                return 0;
            }
        }
        _ => {}
    }
    let result = DefSubclassProc(edit, message, w, l);
    match message {
        WM_SETTEXT | WM_CHAR | EM_REPLACESEL | WM_CUT | WM_CLEAR | WM_UNDO | EM_UNDO => {
            cancel_check(edit);
            MARKS.with(|map| map.borrow_mut().remove(&edit));
            SetTimer(edit, CHECK_TIMER, 310, None);
        }
        WM_VSCROLL | WM_MOUSEWHEEL | EM_LINESCROLL | WM_SIZE | WM_SETFOCUS => {
            SetTimer(edit, CHECK_TIMER, 180, None);
        }
        WM_PAINT => {
            let dc = GetDC(edit);
            draw(edit, dc);
            ReleaseDC(edit, dc);
        }
        WM_PRINTCLIENT => draw(edit, w as HDC),
        _ => {}
    }
    result
}

#[cfg(test)]
#[test]
fn windows_checker_returns_an_exact_misspelling_range_and_a_suggestion() {
    unsafe {
        if !ENGINE.with(|engine| engine.get_or_init(|| Engine::new()).checker.is_some()) {
            return;
        }
        let data: Vec<_> = "this is a misspeled word".encode_utf16().collect();
        let marks = check(&data, 100);
        let mark = marks
            .iter()
            .find(|mark| mark.word == "misspeled")
            .expect("Windows flagged the misspelling");
        assert_eq!(mark.range, 110..119);
        assert!(suggestions(&mark.word)
            .iter()
            .any(|word| word.eq_ignore_ascii_case("misspelled")));
    }
}
