use super::*;
use std::collections::VecDeque;

const MAX_QUEUE: usize = 20;
const MAX_PENDING: usize = 50;

pub struct Message {
    prompt: String,
    attachments: Vec<(String, Value)>,
    goal: String,
    options: Value,
}

impl Message {
    fn title(&self) -> String {
        let caption = self.prompt.trim().lines().next().unwrap_or("");
        if caption.is_empty() {
            return format!("{} attachment(s)", self.attachments.len());
        }
        let mut short: String = caption.chars().take(72).collect();
        if caption.chars().nth(72).is_some() {
            short.push('…');
        }
        short
    }

    fn input(&self) -> Value {
        models::prompt_input(&self.prompt, &self.attachments)
    }
}

pub type Queues = HashMap<String, VecDeque<Message>>;

impl App {
    pub fn can_follow_up(&self) -> bool {
        self.online
            && self.busy
            && !self.selected.is_empty()
            && !self.live_turn.is_empty()
            && !self.starting_turn()
            && !self.extra.scheduled_window
    }

    pub fn queued_count(&self) -> usize {
        self.followups.get(&self.selected).map_or(0, VecDeque::len)
    }

    pub fn submit_follow_up(&mut self, prompt: String) {
        if !self.can_follow_up() {
            return;
        }
        let id = self.selected.clone();
        let will_steer = !self.server.antigravity && theme::workflow(|settings| settings.steer_followups)
            && self.extra.draft.goal.is_empty();
        let steer_in_flight = self
            .pending
            .values()
            .any(|p| matches!(p, Pending::Steer(chat, _) if chat == &id));
        if will_steer && steer_in_flight {
            self.show_steer_feedback("Steer pending");
            return;
        }
        let total = self.followups.values().map(VecDeque::len).sum::<usize>()
            + self
                .pending
                .values()
                .filter(|p| matches!(p, Pending::Steer(..)))
                .count();
        if self.queued_count() >= MAX_QUEUE || total >= MAX_PENDING {
            self.info("The follow-up queue is full. Your draft is here.");
            return;
        }
        let message = Message {
            options: self.turn_options(),
            prompt,
            attachments: std::mem::take(&mut self.extra.draft.items),
            goal: std::mem::take(&mut self.extra.draft.goal),
        };
        set(self.input, "");
        self.drafts.remove(&id);
        if will_steer {
            let params =
                json!({"threadId":id,"expectedTurnId":self.live_turn,"input":message.input()});
            self.req(Pending::Steer(id, Box::new(message)), "turn/steer", params);
            self.show_steer_feedback("Steering…");
        } else {
            self.followups.entry(id).or_default().push_back(message);
            self.info(&format!(
                "{} follow-up(s) queued for the next turn.",
                self.queued_count()
            ));
        }
    }

    pub fn start_follow_up(&mut self, id: &str) -> bool {
        let Some(message) = self.followups.get(id).and_then(|queue| queue.front()) else {
            return false;
        };
        if !self.online
            || self
                .pending
                .values()
                .any(|p| matches!(p, Pending::Queued(chat) if chat == id))
        {
            return false;
        }
        let mut params = message.options.clone();
        let goal = message.goal.clone();
        params["input"] = message.input();
        if id == self.selected {
            self.busy = true;
            self.live_turn.clear();
            self.info("Sending queued follow-up…");
        } else if let Some(run) = self.background.get_mut(id) {
            run.turn.clear();
        }
        if !goal.is_empty() {
            self.req(
                Pending::Goal,
                "thread/goal/set",
                json!({"threadId":id,"objective":goal,"origin":"user"}),
            );
        }
        self.req(Pending::Queued(id.into()), "turn/start", params);
        true
    }

    pub fn resume_follow_up(&mut self) {
        if self.busy
            || self.loading
            || !self.online
            || self.queued_count() == 0
            || self.selected.is_empty()
        {
            return;
        }
        let id = self.selected.clone();
        if self.resumed {
            self.start_follow_up(&id);
            return;
        }
        let message = &self.followups[&id][0];
        let mut params = json!({"threadId":id,"cwd":message.options["cwd"]});
        for key in ["permissions", "runtimeWorkspaceRoots"] {
            if !message.options[key].is_null() {
                params[key] = message.options[key].clone();
            }
        }
        self.busy = true;
        self.info("Opening chat to send the next queued follow-up…");
        self.req(Pending::ResumeQueued(id), "thread/resume", params);
    }

    fn pop_follow_up(&mut self, id: &str, index: usize) -> Option<Message> {
        let queue = self.followups.get_mut(id)?;
        let message = queue.remove(index)?;
        if queue.is_empty() {
            self.followups.remove(id);
        }
        Some(message)
    }

    pub fn follow_up_reply(&mut self, pending: Pending, reply: &Value) {
        let result = &reply["result"];
        let error = reply["error"]["message"].as_str();
        match pending {
            Pending::Steer(id, message) => {
                if error.is_some() {
                    self.followups
                        .entry(id.clone())
                        .or_default()
                        .push_front(*message);
                    if self.selected == id {
                        self.show_steer_feedback("Queued");
                    }
                } else if self.selected == id && self.busy {
                    self.show_running_status();
                    self.show_steer_feedback("Follow-up sent to the current turn");
                }
            }
            Pending::Queued(id) => {
                if error.is_some() {
                    self.follow_up_failed(&id);
                } else {
                    self.pop_follow_up(&id, 0);
                    let turn = strv(&result["turn"], "id");
                    if self.selected == id {
                        if self.live_turn.is_empty() && self.busy {
                            self.live_turn = turn.into();
                        }
                    } else if let Some(run) = self.background.get_mut(&id) {
                        if run.turn.is_empty() {
                            run.turn = turn.into();
                        }
                    }
                }
            }
            Pending::ResumeQueued(id) => {
                let thread = &result["thread"];
                if error.is_some()
                    || self.selected != id
                    || strv(thread, "id") != id
                    || entries(&thread["turns"]).any(|turn| strv(turn, "status") == "inProgress")
                {
                    self.follow_up_failed(&id);
                } else {
                    self.resumed = true;
                    if thread["turns"].is_array() {
                        self.history = History::load(thread);
                        self.dirty = true;
                    }
                    if !self.start_follow_up(&id) {
                        self.follow_up_failed(&id);
                    }
                }
            }
            _ => unreachable!(),
        }
    }

    fn follow_up_failed(&mut self, id: &str) {
        if self.selected == id {
            self.busy = false;
            self.live_turn.clear();
            self.resumed = false;
            self.info("Could not send the next follow-up. It is still in your queue.");
        } else {
            self.background.remove(id);
        }
        self.req(
            Pending::Release,
            "thread/unsubscribe",
            json!({"threadId":id}),
        );
        self.schedule_idle_release();
        self.rebuild_list();
    }

    pub unsafe fn manage_followups(&mut self) {
        let id = self.selected.clone();
        let Some(queue) = self.followups.get(&id) else {
            return;
        };
        let sending = self
            .pending
            .values()
            .any(|p| matches!(p, Pending::Queued(chat) if chat == &id));
        let can_restore = !sending
            && text(self.input).trim().is_empty()
            && self.extra.draft.items.is_empty()
            && self.extra.draft.goal.is_empty();
        let selection =
            chatmenu::themed_popup(self.w, self.btn(PLUS), TPM_BOTTOMALIGN, |menu| {
                for (index, message) in queue.iter().enumerate() {
                    let actions = CreatePopupMenu();
                    if actions != 0 {
                        chatmenu::add_row(
                            actions,
                            index + 1,
                            "Return to composer",
                            "↗",
                            !can_restore,
                            0,
                        );
                        chatmenu::add_row(
                            actions,
                            index + 101,
                            "Remove from queue",
                            "×",
                            sending,
                            0,
                        );
                        chatmenu::add_row(menu, index + 201, &message.title(), "", false, actions);
                    }
                }
            });
        if (1..=MAX_QUEUE).contains(&selection) && can_restore {
            if let Some(message) = self.pop_follow_up(&id, selection - 1) {
                set(self.input, &message.prompt);
                self.extra.draft.items = message.attachments;
                self.extra.draft.goal = message.goal;
                SetFocus(self.input);
                self.info("Follow-up returned to the composer.");
            }
        } else if (101..101 + MAX_QUEUE).contains(&selection) && !sending {
            self.pop_follow_up(&id, selection - 101);
            self.info("Follow-up removed from the queue.");
        }
    }
}
