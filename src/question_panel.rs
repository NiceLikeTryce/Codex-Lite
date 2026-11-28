use super::*;
use questions::Question;
use windows_sys::Win32::UI::{
    Input::KeyboardAndMouse::{IsWindowEnabled, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT},
    Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
};

pub const COMMAND: u32 = WM_APP + 96;
pub const REOPEN: usize = 151;
const HEADER: i32 = 3400;
const PROMPT: i32 = 3401;
const CHOICES: i32 = 3402;
const CUSTOM: i32 = 3403;
const LATER: i32 = 3404;
const BACK: i32 = 3405;
const NEXT: i32 = 3406;
const SKIP: i32 = 3407;
const KEYBOARD_HINT: i32 = 3408;
const TEMPLATE: [u32; 6] = [
    WS_CHILD | WS_CLIPCHILDREN | DS_CONTROL as u32,
    WS_EX_CONTROLPARENT,
    0,
    0,
    0,
    0,
];
pub(super) const ROW_PAD: i32 = 7;
const CORNER_RADIUS: i32 = 16;
const CHOICE_HOVER_SUBCLASS: usize = 150;

#[derive(Clone, PartialEq, Eq)]
enum Origin {
    Live(Value),
    Async(String),
}

#[derive(Clone, PartialEq, Eq)]
struct Key {
    chat: String,
    origin: Origin,
}

#[derive(Clone)]
enum Answer {
    Option(usize),
    Custom(String),
}

impl Answer {
    fn value<'a>(&'a self, question: &'a Question) -> &'a str {
        match self {
            Self::Option(index) => &question.choices[*index].0,
            Self::Custom(text) => text,
        }
    }
}

struct Flow {
    key: Key,
    questions: Vec<Question>,
    answers: Vec<Option<Answer>>,
    custom_drafts: Vec<String>,
    step: usize,
    review: bool,
    revising: bool,
    deferred: bool,
}

impl Flow {
    fn new(key: Key, questions: Vec<Question>) -> Self {
        let preselect = matches!(&key.origin, Origin::Async(_));
        let answers = questions
            .iter()
            .map(|question| {
                (preselect && !question.choices.is_empty()).then_some(Answer::Option(0))
            })
            .collect();
        Self {
            key,
            answers,
            custom_drafts: vec![String::new(); questions.len()],
            questions,
            step: 0,
            review: false,
            revising: false,
            deferred: false,
        }
    }
}

#[derive(Default)]
struct View {
    rows: Vec<(String, String)>,
    custom_row: Option<usize>,
    review: bool,
    review_complete: bool,
    secret: bool,
    allowed: bool,
    submitting: bool,
    action_title: &'static str,
    hovered: Option<usize>,
    pressed_choice: Option<(usize, usize)>,
    generation: usize,
}

pub struct Panel {
    pub window: H,
    pub notice: H,
    flows: Vec<Flow>,
    shown: Option<Key>,
    preferred: Option<Key>,
    notice_visible: bool,
    generation: usize,
}

enum ResultAction {
    Live(Value, serde_json::Map<String, Value>),
    Async(String, HashMap<String, String>),
}

impl Panel {
    pub unsafe fn new(owner: H, font: HFONT) -> Self {
        let window = CreateDialogIndirectParamW(
            GetModuleHandleW(std::ptr::null()),
            TEMPLATE.as_ptr().cast(),
            owner,
            Some(procedure),
            font,
        );
        let notice = control(
            owner,
            "BUTTON",
            "Continue questions",
            WS_TABSTOP | BS_OWNERDRAW as u32,
            REOPEN,
            font,
        );
        ShowWindow(notice, SW_HIDE);
        appearance::install_hover(notice);
        Self {
            window,
            notice,
            flows: Vec::new(),
            shown: None,
            preferred: None,
            notice_visible: false,
            generation: 0,
        }
    }

    pub fn visible(&self) -> bool {
        self.shown.is_some()
    }

    pub fn notice_visible(&self) -> bool {
        self.notice_visible
    }

    pub fn visible_height(&self, available: i32) -> i32 {
        if self.visible() {
            (available - 152).clamp(182, 315)
        } else {
            0
        }
    }

    pub unsafe fn set_font(&self, font: HFONT) {
        for id in [
            HEADER,
            PROMPT,
            CHOICES,
            CUSTOM,
            LATER,
            BACK,
            NEXT,
            SKIP,
            KEYBOARD_HINT,
        ] {
            SendDlgItemMessageW(self.window, id, WM_SETFONT, font as usize, 1);
        }
        SendMessageW(self.notice, WM_SETFONT, font as usize, 1);
        reflow(self.window);
    }

    pub unsafe fn place(&self, left: i32, width: i32, bottom: i32, height: i32) {
        let quiet = appearance::sidebar_motion_width(GetParent(self.window)).is_some();
        let flags = SWP_NOACTIVATE | if quiet { SWP_NOREDRAW } else { 0 };
        if self.visible() {
            let mut before: RECT = zeroed();
            GetClientRect(self.window, &mut before);
            let placed = SetWindowPos(
                self.window,
                HWND_TOP,
                left,
                bottom - height,
                width,
                height,
                flags,
            );
            if placed != 0 && (before.right, before.bottom) != (width, height) {
                let dpi = windows_sys::Win32::UI::HiDpi::GetDpiForWindow(self.window).max(96);
                let diameter = (2 * CORNER_RADIUS * dpi as i32 / 96).min(width).min(height);
                let region = CreateRoundRectRgn(0, 0, width + 1, height + 1, diameter, diameter);
                if region != 0 && SetWindowRgn(self.window, region, i32::from(!quiet)) == 0 {
                    DeleteObject(region);
                }
            }
        }
        if self.notice_visible() {
            SetWindowPos(
                self.notice,
                HWND_TOP,
                left + width - 164,
                49,
                154,
                32,
                flags,
            );
        }
    }

    fn offer(&mut self, key: Key, questions: Vec<Question>) -> bool {
        if self.window == 0 || questions.is_empty() {
            return false;
        }
        if !self.flows.iter().any(|flow| flow.key == key) {
            self.flows.push(Flow::new(key, questions));
        }
        true
    }

    pub fn offer_live(&mut self, chat: &str, id: &Value, params: &Value) -> bool {
        !chat.is_empty()
            && self.offer(
                Key {
                    chat: chat.into(),
                    origin: Origin::Live(id.clone()),
                },
                questions::parse(params),
            )
    }

    pub fn clear_live(&mut self, chat: Option<&str>) {
        self.flows.retain(|flow| {
            !matches!(flow.key.origin, Origin::Live(_))
                || chat.is_some_and(|chat| flow.key.chat != chat)
        });
    }

    pub fn resolve_live(&mut self, id: &Value) {
        self.flows
            .retain(|flow| flow.key.origin != Origin::Live(id.clone()));
    }

    fn next_for(&self, chat: &str, include_deferred: bool) -> Option<&Flow> {
        let available =
            |flow: &&Flow| flow.key.chat == chat && (include_deferred || !flow.deferred);
        self.flows
            .iter()
            .filter(available)
            .find(|flow| self.preferred.as_ref() == Some(&flow.key))
            .or_else(|| {
                self.flows
                    .iter()
                    .filter(available)
                    .find(|flow| matches!(flow.key.origin, Origin::Live(_)))
            })
            .or_else(|| {
                self.flows
                    .iter()
                    .filter(available)
                    .find(|flow| self.shown.as_ref() == Some(&flow.key))
            })
            .or_else(|| self.flows.iter().rev().find(available))
    }

    fn reopen(&mut self, chat: &str) {
        if let Some(key) = self.next_for(chat, true).map(|flow| flow.key.clone()) {
            if let Some(flow) = self.flows.iter_mut().find(|flow| flow.key == key) {
                flow.deferred = false;
                self.preferred = Some(key);
            }
        }
    }

    fn retain_async(&mut self, chat: &str, history: &History) {
        self.flows.retain(|flow| {
            flow.key.chat != chat
                || match &flow.key.origin {
                    Origin::Async(item) => history.has_open_questions(item),
                    Origin::Live(_) => true,
                }
        });
    }

    unsafe fn capture(&mut self) {
        if let Some(flow) = self
            .shown
            .as_ref()
            .and_then(|key| self.flows.iter_mut().find(|f| &f.key == key))
        {
            if !flow.review {
                flow.answers[flow.step] = read_answer(self.window, &flow.questions[flow.step]);
                if flow.questions[flow.step].allow_custom {
                    flow.custom_drafts[flow.step] = text(GetDlgItem(self.window, CUSTOM));
                }
            }
        }
    }

    unsafe fn sync(&mut self, chat: &str, display: bool, can_submit: bool, composer: H) -> bool {
        let next = display
            .then(|| self.next_for(chat, false))
            .flatten()
            .map(|flow| flow.key.clone());
        let notice = display && next.is_none() && self.next_for(chat, true).is_some();
        let changed = self.shown != next || self.notice_visible != notice;
        if self.shown != next {
            let focus = GetFocus();
            let had_focus = focus == self.window || IsChild(self.window, focus) != 0;
            self.capture();
            self.shown = next;
            ShowWindow(
                self.window,
                if self.visible() { SW_SHOWNA } else { SW_HIDE },
            );
            if self.visible() {
                self.mount(can_submit);
                if had_focus || focus == composer {
                    self.focus();
                }
            }
        }
        self.notice_visible = notice;
        if changed {
            ShowWindow(self.notice, if notice { SW_SHOWNA } else { SW_HIDE });
        }
        if let Some(flow) = self
            .shown
            .as_ref()
            .and_then(|key| self.flows.iter().find(|f| &f.key == key))
        {
            (*view_pointer(self.window)).allowed = !matches!(flow.key.origin, Origin::Async(_))
                || can_submit
                || (!flow.review && flow.questions.len() > 1);
            refresh_actions(self.window);
        }
        changed
    }

    unsafe fn focus(&self) {
        let id = if view(self.window).rows.is_empty() {
            CUSTOM
        } else {
            CHOICES
        };
        SetFocus(GetDlgItem(self.window, id));
    }

    unsafe fn mount(&mut self, can_submit: bool) {
        let Some(flow) = self
            .shown
            .as_ref()
            .and_then(|key| self.flows.iter().find(|f| &f.key == key))
        else {
            return;
        };
        let review = flow.review;
        let question = &flow.questions[flow.step];
        let count = flow.questions.len();
        let child = self.window;
        self.generation = self.generation.wrapping_add(1);
        let default = if review {
            None
        } else {
            flow.answers[flow.step].as_ref()
        };
        let mut rows = if review {
            flow.questions
                .iter()
                .zip(&flow.answers)
                .map(|(q, answer)| {
                    let value = answer.as_ref().map(|answer| {
                        if q.secret {
                            "Hidden answer"
                        } else {
                            answer.value(q)
                        }
                    });
                    (q.text.clone(), value.unwrap_or("Unanswered").to_owned())
                })
                .collect::<Vec<_>>()
        } else {
            question.choices.clone()
        };
        let custom_row =
            (!review && question.allow_custom && !rows.is_empty()).then_some(rows.len());
        if custom_row.is_some() {
            rows.push(("Write my own answer".into(), String::new()));
        }
        let action_title = if review {
            "Confirm"
        } else if flow.revising {
            "Back to review"
        } else if count == 1 {
            "Confirm"
        } else if flow.step + 1 == count {
            "Review answers"
        } else {
            "Next"
        };
        *view_pointer(child) = View {
            rows,
            custom_row,
            review,
            review_complete: flow.answers.iter().all(Option::is_some),
            secret: question.secret && !review,
            allowed: !matches!(flow.key.origin, Origin::Async(_))
                || can_submit
                || (!review && count > 1),
            action_title,
            hovered: None,
            pressed_choice: None,
            submitting: false,
            generation: self.generation,
        };

        let header = if review {
            "Review your answers".into()
        } else if count == 1 {
            "Question from Codex".into()
        } else {
            format!("Question {} of {count}", flow.step + 1)
        };
        set(GetDlgItem(child, HEADER), &header);
        set(
            GetDlgItem(child, KEYBOARD_HINT),
            if review {
                "Ctrl+Enter to submit"
            } else if question.choices.is_empty() {
                "Enter to continue"
            } else {
                "1–9 to choose"
            },
        );
        let prompt = if review {
            "Select an answer to edit it.".into()
        } else if question.heading.is_empty() {
            question.text.clone()
        } else {
            format!("{}\r\n{}", question.heading, question.text)
        };
        set(GetDlgItem(child, PROMPT), &prompt);
        let edit = GetDlgItem(child, CUSTOM);
        SendMessageW(
            edit,
            EM_SETPASSWORDCHAR,
            if view(child).secret { 0x2022 } else { 0 },
            0,
        );
        set(
            edit,
            if review {
                ""
            } else {
                &flow.custom_drafts[flow.step]
            },
        );
        show_control(child, SKIP, matches!(flow.key.origin, Origin::Live(_)));
        show_control(child, BACK, review || flow.revising || flow.step > 0);
        set(
            GetDlgItem(child, BACK),
            if review { "Edit answer" } else { "Back" },
        );

        let list = GetDlgItem(child, CHOICES);
        SendMessageW(list, WM_SETREDRAW, 0, 0);
        SendMessageW(list, LB_RESETCONTENT, 0, 0);
        for (title, details) in &view(child).rows {
            let accessible = if details.is_empty() {
                title.clone()
            } else {
                format!("{title} — {details}")
            };
            SendMessageW(list, LB_ADDSTRING, 0, wide(&accessible).as_ptr() as isize);
        }
        let selected = if review {
            Some(flow.step)
        } else {
            match default {
                Some(Answer::Option(i)) => Some(*i),
                Some(Answer::Custom(_)) => custom_row,
                None => None,
            }
        };
        SendMessageW(list, LB_SETCURSEL, selected.unwrap_or(usize::MAX), 0);
        SendMessageW(list, WM_SETREDRAW, 1, 0);
        show_control(child, CHOICES, !view(child).rows.is_empty());
        refresh_actions(child);
        reflow(child);
        InvalidateRect(child, std::ptr::null(), 1);
    }

    unsafe fn handle(
        &mut self,
        command: i32,
        generation: usize,
        can_submit: bool,
    ) -> Option<ResultAction> {
        if self.generation != generation {
            return None;
        }
        let key = self.shown.clone()?;
        self.capture();
        let flow = self.flows.iter_mut().find(|flow| flow.key == key)?;
        let result = match command {
            LATER => {
                flow.deferred = true;
                return None;
            }
            SKIP => {
                let Origin::Live(id) = &key.origin else {
                    return None;
                };
                ResultAction::Live(id.clone(), serde_json::Map::new())
            }
            BACK | CHOICES if flow.review => {
                if let Some(row) =
                    selected_row(self.window).filter(|&row| row < flow.questions.len())
                {
                    flow.step = row;
                    flow.review = false;
                    flow.revising = true;
                    self.mount(can_submit);
                    self.focus();
                }
                return None;
            }
            BACK => {
                if flow.revising {
                    flow.review = true;
                    flow.revising = false;
                } else {
                    flow.step = flow.step.saturating_sub(1);
                }
                self.mount(can_submit);
                self.focus();
                return None;
            }
            NEXT if flow.answers[flow.step].is_some()
                && !flow.review
                && flow.questions.len() > 1 =>
            {
                if flow.revising || flow.step + 1 == flow.questions.len() {
                    flow.review = true;
                    flow.revising = false;
                } else {
                    flow.step += 1;
                }
                self.mount(can_submit);
                self.focus();
                return None;
            }
            NEXT if flow.answers.iter().all(Option::is_some) => {
                let answers = flow
                    .questions
                    .iter()
                    .zip(&flow.answers)
                    .map(|(q, a)| (q.id.clone(), a.as_ref().unwrap().value(q).to_owned()));
                match &key.origin {
                    Origin::Live(id) => ResultAction::Live(
                        id.clone(),
                        answers
                            .map(|(id, value)| (id, json!({"answers":[value]})))
                            .collect(),
                    ),
                    Origin::Async(item) if can_submit => {
                        ResultAction::Async(item.clone(), answers.collect())
                    }
                    _ => return None,
                }
            }
            _ => return None,
        };
        if matches!(result, ResultAction::Live(..)) {
            self.flows.retain(|flow| flow.key != key);
        }
        Some(result)
    }

    pub unsafe fn keyboard(&self, message: &MSG) -> bool {
        if !self.visible()
            || message.message != WM_KEYDOWN
            || !(message.hwnd == self.window || IsChild(self.window, message.hwnd) != 0)
        {
            return false;
        }
        let id = GetDlgCtrlID(message.hwnd);
        if message.wParam == VK_ESCAPE as usize {
            post(self.window, LATER);
            return true;
        }
        if message.wParam == VK_RETURN as usize && GetKeyState(VK_CONTROL as i32) < 0 {
            if IsWindowEnabled(GetDlgItem(self.window, NEXT)) != 0 {
                post(self.window, NEXT);
            }
            return true;
        }
        if id != CUSTOM
            && (b'1' as usize..=b'9' as usize).contains(&message.wParam)
            && GetKeyState(VK_CONTROL as i32) >= 0
            && GetKeyState(VK_MENU as i32) >= 0
        {
            let row = message.wParam - b'1' as usize;
            if row < view(self.window).rows.len() {
                SendDlgItemMessageW(self.window, CHOICES, LB_SETCURSEL, row, 0);
                refresh_actions(self.window);
                let next = if view(self.window).custom_row == Some(row) {
                    CUSTOM
                } else {
                    CHOICES
                };
                SetFocus(GetDlgItem(self.window, next));
                return true;
            }
        }
        if message.wParam == VK_RETURN as usize && matches!(id, CHOICES | CUSTOM) {
            if id == CHOICES
                && view(self.window).custom_row.is_some()
                && view(self.window).custom_row == selected_row(self.window)
            {
                SetFocus(GetDlgItem(self.window, CUSTOM));
                return true;
            }
            let action = if view(self.window).review && id == CHOICES {
                CHOICES
            } else {
                NEXT
            };
            if action == CHOICES || IsWindowEnabled(GetDlgItem(self.window, NEXT)) != 0 {
                post(self.window, action);
            }
            return true;
        }
        false
    }

    pub unsafe fn owns(&self, hwnd: H) -> bool {
        self.window != 0 && (hwnd == self.window || IsChild(self.window, hwnd) != 0)
    }
}

impl App {
    fn async_prompt_questions(&self, item: &str) -> Vec<Question> {
        self.history
            .async_questions
            .get(item)
            .into_iter()
            .flatten()
            .enumerate()
            .filter_map(|(index, question)| {
                let id = questions::answer_key(item, index);
                if question.title.is_empty() || self.history.question_answers.contains_key(&id) {
                    return None;
                }
                Some(Question {
                    id,
                    heading: String::new(),
                    text: question.title.clone(),
                    choices: question
                        .options
                        .iter()
                        .cloned()
                        .map(|label| (label, String::new()))
                        .collect(),
                    allow_custom: true,
                    secret: false,
                })
            })
            .collect()
    }

    pub fn open_async_questions(&mut self, item: &str) {
        let prompts = self.async_prompt_questions(item);
        let key = Key {
            chat: self.selected.clone(),
            origin: Origin::Async(item.into()),
        };
        if self.question_panel.offer(key.clone(), prompts) {
            unsafe {
                self.question_panel.capture();
            }
            if let Some(flow) = self
                .question_panel
                .flows
                .iter_mut()
                .find(|flow| flow.key == key)
            {
                flow.deferred = false;
                self.question_panel.preferred = Some(key);
            }
            self.update_question_panel();
            unsafe {
                self.question_panel.focus();
            }
        }
    }

    pub fn update_question_panel(&mut self) {
        if !self.loading {
            self.question_panel
                .retain_async(&self.selected, &self.history);
            if let Some((item, _, _)) = self.history.messages.last() {
                if self.history.has_open_questions(item) {
                    let prompts = self.async_prompt_questions(item);
                    self.question_panel.offer(
                        Key {
                            chat: self.selected.clone(),
                            origin: Origin::Async(item.clone()),
                        },
                        prompts,
                    );
                }
            }
        }
        let display = !self.selected.is_empty()
            && self.settings.is_none()
            && !self.diff_mode
            && !self.extra.scheduled_window;
        let may_submit = self.can_submit_question_answers();
        let submitting = self.pending.values().any(|request| {
            matches!(
                request,
                Pending::QuestionResume(..)
            ) || matches!(request, Pending::QuestionSend(chat, _) | Pending::QuestionSteer(chat, _) if chat == &self.selected)
        });
        unsafe {
            let focused = self.question_panel.owns(GetFocus());
            if self
                .question_panel
                .sync(&self.selected, display, may_submit, self.input)
            {
                self.layout();
                if focused && !self.question_panel.visible() && display {
                    ShowWindow(self.input, SW_SHOWNA);
                    SetFocus(self.input);
                }
            }
            if self.question_panel.visible() {
                let pane = self.question_panel.window;
                let is_async = self
                    .question_panel
                    .shown
                    .as_ref()
                    .is_some_and(|key| matches!(&key.origin, Origin::Async(_)));
                let view = &mut *view_pointer(pane);
                if view.submitting != (submitting && is_async) {
                    view.submitting = submitting && is_async;
                    refresh_actions(pane);
                }
            }
        }
    }

    pub fn reopen_questions(&mut self) {
        self.question_panel.reopen(&self.selected);
        self.update_question_panel();
        if self.question_panel.visible() {
            unsafe {
                self.question_panel.focus();
            }
        }
    }

    pub unsafe fn question_command(&mut self, command: usize, token: isize) {
        let may_submit = self.can_submit_question_answers();
        let Some(action) = self
            .question_panel
            .handle(command as i32, token as usize, may_submit)
        else {
            self.render();
            return;
        };
        match action {
            ResultAction::Live(id, answers) => self
                .server
                .send(json!({"id":id,"result":{"answers":answers}})),
            ResultAction::Async(item, choices) => self.submit_question_answers(&item, &choices),
        }
        self.render();
    }
}

unsafe fn view_pointer(pane: H) -> *mut View {
    GetWindowLongPtrW(pane, GWLP_USERDATA) as *mut View
}

unsafe fn view(pane: H) -> &'static View {
    &*view_pointer(pane)
}

unsafe fn post(pane: H, command: i32) {
    PostMessageW(
        GetParent(pane),
        COMMAND,
        command as usize,
        view(pane).generation as isize,
    );
}

unsafe fn selected_row(pane: H) -> Option<usize> {
    usize::try_from(SendDlgItemMessageW(pane, CHOICES, LB_GETCURSEL, 0, 0)).ok()
}

unsafe fn show_control(pane: H, id: i32, visible: bool) {
    let control = GetDlgItem(pane, id);
    if (GetWindowLongPtrW(control, GWL_STYLE) & WS_VISIBLE as isize != 0) != visible {
        ShowWindow(control, if visible { SW_SHOWNA } else { SW_HIDE });
    }
}

unsafe fn read_answer(pane: H, question: &Question) -> Option<Answer> {
    let selected = selected_row(pane);
    if let Some(row) = selected.filter(|&row| row < question.choices.len()) {
        return Some(Answer::Option(row));
    }
    if question.allow_custom
        && (question.choices.is_empty() || selected == Some(question.choices.len()))
    {
        let value = text(GetDlgItem(pane, CUSTOM));
        if !value.trim().is_empty() {
            return Some(Answer::Custom(value));
        }
    }
    None
}

unsafe fn refresh_actions(pane: H) {
    let data = view(pane);
    let row = selected_row(pane);
    let custom =
        !data.review && (data.rows.is_empty() || (row.is_some() && row == data.custom_row));
    let edit = GetDlgItem(pane, CUSTOM);
    let before = GetWindowLongPtrW(edit, GWL_STYLE) & WS_VISIBLE as isize != 0;
    show_control(pane, CUSTOM, custom);
    let action = GetDlgItem(pane, NEXT);
    let caption = if data.submitting && !data.allowed {
        "Submitting…"
    } else {
        data.action_title
    };
    if text(action) != caption {
        set(action, caption);
    }
    EnableWindow(
        GetDlgItem(pane, NEXT),
        (data.allowed
            && (if data.review {
                data.review_complete
            } else if custom {
                !text(edit).trim().is_empty()
            } else {
                row.is_some()
            })) as i32,
    );
    if custom != before {
        reflow(pane);
    }
}

unsafe fn wrapped_size(dc: HDC, width: i32, value: &str) -> i32 {
    if value.is_empty() {
        return 0;
    }
    let mut rect = RECT {
        right: width.max(1),
        ..zeroed()
    };
    DrawTextW(
        dc,
        wide(value).as_ptr(),
        -1,
        &mut rect,
        DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX | DT_EDITCONTROL,
    );
    rect.bottom
}

unsafe fn reflow(pane: H) {
    if pane == 0 || GetWindowLongPtrW(pane, GWLP_USERDATA) == 0 {
        return;
    }
    let mut pane_rect: RECT = zeroed();
    GetClientRect(pane, &mut pane_rect);
    if pane_rect.right < 200 || pane_rect.bottom < 120 {
        return;
    }
    let width = pane_rect.right - 28;
    let bottom = pane_rect.bottom;
    let title = GetDlgItem(pane, PROMPT);
    let list = GetDlgItem(pane, CHOICES);
    let dc = GetDC(pane);
    if dc == 0 {
        return;
    }
    let old = SelectObject(dc, SendMessageW(title, WM_GETFONT, 0, 0));
    let desired_prompt_height = wrapped_size(dc, width - 22, &text(title)) + 6;
    let mut metrics: TEXTMETRICW = zeroed();
    GetTextMetricsW(dc, &mut metrics);
    let header_height = (metrics.tmHeight + 5).max(23);
    let prompt_top = 10 + header_height + 5;
    let input_height = (metrics.tmHeight + 8).max(28);
    let button_height = (metrics.tmHeight + 9).max(28);
    let button_top = bottom - button_height - 10;
    let prompt_height = desired_prompt_height.clamp(26, bottom / 3);
    let place = |id, x, y, w, h| {
        MoveWindow(GetDlgItem(pane, id), x, y, w, h, 1);
    };
    place(HEADER, 14, 10, width / 2, header_height);
    place(KEYBOARD_HINT, 14 + width / 2, 10, width - width / 2, header_height);
    place(PROMPT, 14, prompt_top, width, prompt_height);
    ShowScrollBar(
        title,
        SB_VERT,
        (desired_prompt_height > prompt_height) as i32,
    );
    let list_top = prompt_top + 5 + prompt_height;
    let has_custom =
        GetWindowLongPtrW(GetDlgItem(pane, CUSTOM), GWL_STYLE) & WS_VISIBLE as isize != 0;
    let custom_y = button_top - input_height - 8;
    let list_end = if has_custom {
        custom_y - 5
    } else {
        button_top - 8
    };
    place(CHOICES, 14, list_top, width, (list_end - list_top).max(22));
    place(CUSTOM, 14, custom_y, width, input_height);
    place(LATER, 14, button_top, 69, button_height);
    place(SKIP, 89, button_top, 68, button_height);
    let back_width = if view(pane).review { 96 } else { 67 };
    place(
        BACK,
        pane_rect.right - 151 - back_width,
        button_top,
        back_width,
        button_height,
    );
    place(NEXT, pane_rect.right - 146, button_top, 132, button_height);

    for (index, (label, details)) in view(pane).rows.iter().enumerate() {
        let available = width - 68;
        let height = ROW_PAD * 2
            + wrapped_size(dc, available, label)
            + if details.is_empty() {
                0
            } else {
                4 + wrapped_size(dc, available, details)
            };
        SendMessageW(
            list,
            LB_SETITEMHEIGHT,
            index,
            height.clamp(29, 254) as isize,
        );
    }
    SelectObject(dc, old);
    ReleaseDC(pane, dc);
}

unsafe fn choice_at(list: H, point: isize) -> Option<usize> {
    let hit = SendMessageW(list, LB_ITEMFROMPOINT, 0, point);
    let row = (hit as u16) as usize;
    let y = (point >> 16) as i16 as i32;
    let mut rect: RECT = zeroed();
    (hit >> 16 == 0
        && SendMessageW(list, LB_GETITEMRECT, row, &mut rect as *mut _ as isize) != LB_ERR as isize
        && (rect.top..rect.bottom).contains(&y))
    .then_some(row)
}

unsafe extern "system" fn choice_hover(
    list: H,
    message: u32,
    w: usize,
    l: isize,
    id: usize,
    _: usize,
) -> isize {
    if message == WM_NCDESTROY {
        RemoveWindowSubclass(list, Some(choice_hover), id);
    } else if matches!(message, WM_LBUTTONDOWN | WM_CANCELMODE | WM_CAPTURECHANGED) {
        let pointer = view_pointer(GetParent(list));
        if let Some(data) = pointer.as_mut() {
            data.pressed_choice = if message == WM_LBUTTONDOWN && !data.review {
                choice_at(list, l).map(|row| (data.generation, row))
            } else {
                None
            };
        }
    } else if message == WM_LBUTTONUP {
        let pane = GetParent(list);
        let pressed = view_pointer(pane).as_mut().and_then(|data| data.pressed_choice.take());
        let released = choice_at(list, l);
        let result = DefSubclassProc(list, message, w, l);
        if let (Some((generation, pressed)), Some(row)) = (pressed, released) {
            if let Some(data) = view_pointer(pane).as_ref() {
                if pressed == row && data.generation == generation && !data.review
                    && selected_row(pane) == Some(row)
                {
                    if data.custom_row == Some(row) {
                        SetFocus(GetDlgItem(pane, CUSTOM));
                    } else if IsWindowEnabled(GetDlgItem(pane, NEXT)) != 0 {
                        post(pane, NEXT);
                    }
                }
            }
        }
        return result;
    } else if message == WM_LBUTTONDBLCLK {
        let pane = GetParent(list);
        if view(pane).review {
            if let Some(row) = choice_at(list, l) {
                SendMessageW(list, LB_SETCURSEL, row, 0);
                refresh_actions(pane);
                post(pane, CHOICES);
            }
        }
        return 0;
    } else if matches!(message, WM_MOUSEMOVE | WM_MOUSELEAVE) {
        let pointer = view_pointer(GetParent(list));
        if !pointer.is_null() {
            let hovered = if message == WM_MOUSEMOVE {
                choice_at(list, l)
            } else {
                None
            };
            let before = std::mem::replace(&mut (*pointer).hovered, hovered);
            if before.is_none() && hovered.is_some() {
                TrackMouseEvent(&mut TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: list,
                    dwHoverTime: 0,
                });
            }
            if before != hovered {
                InvalidateRect(list, std::ptr::null(), 0);
            }
        }
    }
    DefSubclassProc(list, message, w, l)
}

unsafe extern "system" fn procedure(pane: H, message: u32, w: usize, l: isize) -> isize {
    match message {
        WM_INITDIALOG => {
            SetWindowLongPtrW(
                pane,
                GWLP_USERDATA,
                Box::into_raw(Box::<View>::default()) as isize,
            );
            let font = l;
            control(
                pane,
                "STATIC",
                "",
                options::SS_NOPREFIX | popup::CENTER,
                HEADER as usize,
                font,
            );
            control(
                pane,
                "STATIC",
                "",
                options::SS_NOPREFIX | popup::CENTER,
                KEYBOARD_HINT as usize,
                font,
            );
            control(
                pane,
                "EDIT",
                "",
                WS_VSCROLL | (ES_MULTILINE | ES_AUTOVSCROLL | ES_READONLY | ES_CENTER) as u32,
                PROMPT as usize,
                font,
            );
            let list = control(
                pane,
                "LISTBOX",
                "",
                WS_TABSTOP
                    | WS_VSCROLL
                    | (LBS_OWNERDRAWVARIABLE | LBS_NOINTEGRALHEIGHT | LBS_HASSTRINGS | LBS_NOTIFY)
                        as u32,
                CHOICES as usize,
                font,
            );
            SetWindowSubclass(list, Some(choice_hover), CHOICE_HOVER_SUBCLASS, 0);
            let custom = control(
                pane,
                "EDIT",
                "",
                WS_TABSTOP | (ES_AUTOHSCROLL | ES_CENTER) as u32,
                CUSTOM as usize,
                font,
            );
            SendMessageW(
                custom,
                EM_SETCUEBANNER,
                1,
                wide("Type your answer").as_ptr() as isize,
            );
            for (id, label) in [
                (LATER, "Later"),
                (SKIP, "Skip"),
                (BACK, "Back"),
                (NEXT, "Next"),
            ] {
                let button = control(
                    pane,
                    "BUTTON",
                    label,
                    WS_TABSTOP | BS_OWNERDRAW as u32,
                    id as usize,
                    font,
                );
                appearance::install_hover(button);
            }
            1
        }
        WM_SIZE => {
            reflow(pane);
            0
        }
        WM_NCDESTROY => {
            let data = SetWindowLongPtrW(pane, GWLP_USERDATA, 0) as *mut View;
            if !data.is_null() {
                drop(Box::from_raw(data));
            }
            0
        }
        WM_CTLCOLORSTATIC if GetDlgCtrlID(l) == KEYBOARD_HINT => {
            appearance::settings_label(w as HDC, false, true)
        }
        WM_CTLCOLOREDIT if GetDlgCtrlID(l) == CUSTOM => popup::input_color(w as HDC),
        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX | WM_CTLCOLORDLG => {
            appearance::options_color(w as HDC)
        }
        WM_ERASEBKGND => {
            let mut rect: RECT = zeroed();
            GetClientRect(pane, &mut rect);
            FillRect(w as HDC, &rect, appearance::options_color(w as HDC));
            1
        }
        WM_MEASUREITEM => {
            let item = &mut *(l as *mut MEASUREITEMSTRUCT);
            item.itemHeight = 34;
            1
        }
        WM_DRAWITEM => {
            let item = &*(l as *const DRAWITEMSTRUCT);
            if item.CtlID == CHOICES as u32 {
                let state = view(pane);
                appearance::draw_question_option(
                    item,
                    state.rows.get(item.itemID as usize),
                    state.hovered == Some(item.itemID as usize),
                );
            } else {
                appearance::settings_button(
                    item,
                    None,
                    if item.CtlID == NEXT as u32 {
                        appearance::SettingsButton::Primary
                    } else {
                        appearance::SettingsButton::Action
                    },
                );
            }
            1
        }
        WM_COMMAND => {
            let id = (w & 65535) as i32;
            let notify = (w >> 16) as u32;
            match id {
                CHOICES if notify == LBN_SELCHANGE => refresh_actions(pane),
                CUSTOM if notify == EN_CHANGE => refresh_actions(pane),
                LATER | SKIP | BACK | NEXT if notify == BN_CLICKED => post(pane, id),
                _ => {}
            }
            1
        }
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    unsafe fn fixture() -> (H, Panel) {
        let owner = CreateWindowExW(
            0,
            wide("STATIC").as_ptr(),
            std::ptr::null(),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            20,
            32,
            840,
            680,
            0,
            0,
            GetModuleHandleW(std::ptr::null()),
            std::ptr::null(),
        );
        assert_ne!(owner, 0);
        let panel = Panel::new(owner, GetStockObject(DEFAULT_GUI_FONT));
        assert_ne!(panel.window, 0);
        ShowWindow(owner, SW_SHOWNOACTIVATE);
        (owner, panel)
    }

    unsafe fn select_option(panel: &Panel, row: usize) {
        let list = GetDlgItem(panel.window, CHOICES);
        SendMessageW(list, LB_SETCURSEL, row, 0);
        SendMessageW(
            panel.window,
            WM_COMMAND,
            CHOICES as usize | ((LBN_SELCHANGE as usize) << 16),
            list,
        );
    }

    #[test]
    fn question_panel_keeps_all_four_corners_rounded_after_resize() {
        unsafe {
            let (root, mut panel) = fixture();
            assert!(panel.offer_live(
                "chat",
                &json!(1),
                &json!({
                    "questions":[{"id":"one","question":"Choose an option."}]
                })
            ));
            assert!(panel.sync("chat", true, true, 0));
            for (width, height) in [(550, 315), (425, 250)] {
                panel.place(20, width, 480, height);
                let region = CreateRectRgn(0, 0, 0, 0);
                assert!(GetWindowRgn(panel.window, region) != ERROR as i32);
                for (x, y) in [
                    (0, 0),
                    (width - 1, 0),
                    (0, height - 1),
                    (width - 1, height - 1),
                ] {
                    assert_eq!(PtInRegion(region, x, y), 0);
                }
                assert_ne!(PtInRegion(region, width / 2, height / 2), 0);
                DeleteObject(region);
            }
            DestroyWindow(root);
        }
    }

    #[test]
    fn custom_question_drafts_survive_switching_to_a_preset_and_deferring() {
        unsafe {
            let (root, mut panel) = fixture();
            assert!(panel.offer_live(
                "chat",
                &json!(44),
                &json!({
                    "questions":[{"id":"q","question":"Choose or write an answer.","isOther":true,
                        "options":[{"label":"Preset"}]}]
                })
            ));
            assert!(panel.sync("chat", true, true, 0));
            select_option(&panel, 1);
            set(GetDlgItem(panel.window, CUSTOM), "Unsaved custom answer");
            select_option(&panel, 0);
            assert!(panel.handle(LATER, panel.generation, true).is_none());
            panel.sync("chat", true, true, 0);
            panel.reopen("chat");
            assert!(panel.sync("chat", true, true, 0));
            assert_eq!(selected_row(panel.window), Some(0));
            select_option(&panel, 1);
            assert_eq!(
                text(GetDlgItem(panel.window, CUSTOM)),
                "Unsaved custom answer"
            );
            DestroyWindow(root);
        }
    }

    #[test]
    fn question_review_preserves_exact_choices_and_masks_secret_answers() {
        unsafe {
            let (root, mut panel) = fixture();
            let id = json!("request-a");
            assert!(panel.offer_live("chat-a", &id, &json!({"questions":[
                {"id":"priority","header":"Priority","question":"Which task should go first?",
                 "options":[{"label":"Fix search","description":"Find chats, titles, and messages."},{"label":"File previews","description":"Make files easier to review."}]},
                {"id":"token","question":"Enter your private test value.", "isSecret":true}
            ]})));
            assert!(panel.sync("chat-a", true, true, 0));
            panel.place(20, 550, 480, 315);
            let action = GetDlgItem(panel.window, NEXT);
            assert_eq!(text(action), "Next");
            assert_eq!(IsWindowEnabled(action), 0);
            select_option(&panel, 1);
            assert_ne!(IsWindowEnabled(action), 0);
            assert!(panel.handle(NEXT, panel.generation, true).is_none());
            let custom = GetDlgItem(panel.window, CUSTOM);
            assert_ne!(SendMessageW(custom, EM_GETPASSWORDCHAR, 0, 0), 0);
            set(custom, "fixture-only value");
            assert_eq!(text(action), "Review answers");
            assert!(panel.handle(NEXT, panel.generation, true).is_none());
            assert_eq!(text(action), "Confirm");
            assert_eq!(view(panel.window).rows[1].1, "Hidden answer");
            assert_eq!(text(GetDlgItem(panel.window, BACK)), "Edit answer");
            select_option(&panel, 0);
            assert!(panel.handle(BACK, panel.generation, true).is_none());
            assert_eq!(text(action), "Back to review");
            select_option(&panel, 0);
            assert!(panel.handle(NEXT, panel.generation, true).is_none());
            assert_eq!(view(panel.window).rows[0].1, "Fix search");
            assert_eq!(view(panel.window).rows[1].1, "Hidden answer");
            let Some(ResultAction::Live(reply_id, answers)) =
                panel.handle(NEXT, panel.generation, true)
            else {
                panic!("complete review did not produce a live answer");
            };
            assert_eq!(reply_id, id);
            assert_eq!(answers["priority"]["answers"][0], "Fix search");
            assert_eq!(answers["token"]["answers"][0], "fixture-only value");
            assert!(panel.sync("chat-a", true, true, 0));
            assert!(!panel.visible());
            DestroyWindow(root);
        }
    }

    #[test]
    fn async_choices_submit_on_one_click() {
        unsafe {
            let (root, mut panel) = fixture();
            let prompts = questions::parse(&json!({"questions":[{
                "id":"choice","question":"Pick an option.",
                "options":[{"label":"Recommended"},{"label":"Alternative"}]
            }]}));
            assert!(panel.offer(
                Key {
                    chat: "chat".into(),
                    origin: Origin::Async("call_fixture".into())
                },
                prompts
            ));
            assert!(panel.sync("chat", true, false, 0));
            assert_eq!(selected_row(panel.window), Some(0));
            assert!(panel.handle(NEXT, panel.generation, false).is_none());
            panel.sync("chat", true, true, 0);
            panel.place(10, 600, 480, 260);
            let list = GetDlgItem(panel.window, CHOICES);
            let mut bounds: RECT = zeroed();
            assert_ne!(
                SendMessageW(list, LB_GETITEMRECT, 1, &mut bounds as *mut _ as isize),
                LB_ERR as isize
            );
            let point = (((bounds.top + bounds.bottom) / 2) << 16 | 12) as isize;
            SendMessageW(list, WM_LBUTTONDOWN, 1, point);
            SendMessageW(list, WM_LBUTTONUP, 0, point);
            assert_eq!(selected_row(panel.window), Some(1));
            assert_eq!(text(GetDlgItem(panel.window, NEXT)), "Confirm");
            assert_ne!(IsWindowEnabled(GetDlgItem(panel.window, NEXT)), 0);
            let mut command: MSG = zeroed();
            assert_ne!(
                PeekMessageW(&mut command, root, COMMAND, COMMAND, PM_REMOVE),
                0
            );
            SendMessageW(list, WM_LBUTTONDBLCLK, 1, point);
            SendMessageW(list, WM_LBUTTONUP, 0, point);
            let mut duplicate: MSG = zeroed();
            assert_eq!(PeekMessageW(&mut duplicate, root, COMMAND, COMMAND, PM_REMOVE), 0);
            assert_eq!(command.wParam, NEXT as usize);
            let Some(ResultAction::Async(_, answers)) =
                panel.handle(command.wParam as i32, command.lParam as usize, true)
            else {
                panic!("the explicit submit did not return the selected choice");
            };
            assert_eq!(answers["choice"], "Alternative");
            DestroyWindow(root);
        }
    }

    #[test]
    fn deferring_and_switching_chats_preserve_answers_and_ignore_stale_commands() {
        unsafe {
            let (root, mut panel) = fixture();
            let alpha = json!(1);
            let beta = json!(2);
            let fmt = |caption| {
                json!({"questions":[{"id":"priority","question":caption,
                "options":[{"label":"First"},{"label":"Second"}]}]})
            };
            panel.offer_live("alpha", &alpha, &fmt("Alpha question"));
            panel.offer_live("beta", &beta, &fmt("Beta question"));
            assert!(panel.sync("alpha", true, true, 0));
            panel.place(20, 550, 480, 315);
            select_option(&panel, 1);
            let old_token = panel.generation;
            assert!(panel.sync("beta", true, true, 0));
            assert_eq!(text(GetDlgItem(panel.window, PROMPT)), "Beta question");
            assert!(panel.handle(NEXT, old_token, true).is_none());
            assert!(panel.handle(LATER, panel.generation, true).is_none());
            assert!(panel.sync("beta", true, true, 0));
            assert!(!panel.visible() && panel.notice_visible());
            assert!(panel.sync("alpha", true, true, 0));
            assert_eq!(selected_row(panel.window), Some(1));
            panel.resolve_live(&alpha);
            assert!(panel.sync("alpha", true, true, 0));
            assert!(!panel.visible());
            assert!(panel.sync("beta", true, true, 0));
            panel.reopen("beta");
            assert!(panel.sync("beta", true, true, 0));
            assert_eq!(text(GetDlgItem(panel.window, PROMPT)), "Beta question");
            assert_eq!(selected_row(panel.window), None);
            DestroyWindow(root);
        }
    }
}
