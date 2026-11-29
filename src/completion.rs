use super::*;

#[cfg(test)]
#[test]
fn a_replayed_start_cannot_leave_a_finished_chat_working() {
    unsafe {
        let w = CreateWindowExW(
            0, wide("STATIC").as_ptr(), std::ptr::null(), WS_OVERLAPPED,
            0, 0, 900, 700, 0, 0, GetModuleHandleW(std::ptr::null()), std::ptr::null(),
        );
        let mut app = App::new(w, Server::launch(0).unwrap());
        app.selected = "visible-chat".into();
        let started = |id| {
            json!({"method":"turn/started","params":{"threadId":"visible-chat","turn":{"id":id}}})
        };
        app.event(started("first"));
        assert!(app.busy);
        app.event(json!({"method":"turn/completed","params":{
            "threadId":"visible-chat","turn":{"id":"first","status":"completed","items":[]}
        }}));
        app.event(started("first"));
        assert!(!app.busy);
        assert!(app.progress.get().is_none());
        assert!(app.completed_chats.contains("visible-chat"));
        app.event(started("next"));
        app.event(started("first"));
        assert!(app.busy);
        assert_eq!(app.live_turn, "next");
        DestroyWindow(w);
    }
}

#[cfg(test)]
#[test]
fn unfocused_completion_recovers_final_text_without_manual_refresh() {
    unsafe {
        let w = CreateWindowExW(
            0,
            wide("STATIC").as_ptr(),
            std::ptr::null(),
            WS_OVERLAPPED,
            0,
            0,
            900,
            700,
            0,
            0,
            GetModuleHandleW(std::ptr::null()),
            std::ptr::null(),
        );
        let mut app = App::new(w, Server::launch(0).unwrap());
        assert_ne!(GetForegroundWindow(), w);
        app.selected = "background-window".into();
        app.online = true;
        app.history.shown = 24;
        app.event(
            json!({"method":"turn/started","params":{"threadId":app.selected,"turn":{"id":"a"}}}),
        );
        app.event(json!({"method":"turn/completed","params":{"threadId":app.selected,"turn":{"id":"a","status":"completed","items":[]}}}));
        let request = app
            .pending
            .iter()
            .find_map(|(id, p)| {
                matches!(p, Pending::Completion(_, _, turn) if turn == "a").then_some(*id)
            })
            .unwrap();
        let saved = json!({"data":[{"id":"a","status":"completed","items":[
            {"id":"u","type":"userMessage","content":[{"type":"text","text":"Question"}]},
            {"id":"f","type":"agentMessage","phase":"final_answer","text":"Recovered final output"}
        ]}]});
        app.response(request, &json!({"result":saved}));
        app.render();
        assert!(text(app.output).contains("Recovered final output"));
        assert_ne!(GetForegroundWindow(), w);
        app.apply_saved_completion("a", &saved);
        assert_eq!(app.history.messages.len(), 2);
        assert!(!app.dirty);
        app.check_saved_completion("");
        let stale = app.seq;
        app.selected = "different-chat".into();
        app.history = History::default();
        app.response(stale, &json!({"result":saved}));
        assert!(app.history.messages.is_empty());
        DestroyWindow(w);
    }
}

#[cfg(test)]
#[test]
fn background_watcher_recovers_each_turn_once_even_after_the_badge_is_cleared() {
    unsafe {
        let w = CreateWindowExW(
            0,
            wide("STATIC").as_ptr(),
            std::ptr::null(),
            WS_OVERLAPPED,
            0,
            0,
            900,
            700,
            0,
            0,
            GetModuleHandleW(std::ptr::null()),
            std::ptr::null(),
        );
        let mut app = App::new(w, Server::launch(0).unwrap());
        let mut settings = theme::Settings::default();
        settings.general.notifications = theme::CompletionAlerts::Always;
        settings.workflow.steer_followups = false;
        theme::test_palette(settings.clone());
        let alerts = &notifications::COMPLETION_ALERTS_SENT;
        app.selected = "visible-chat".into();
        app.online = true;
        let finished = |id| json!({"id":id,"status":"completed","items":[]});
        app.background.insert(
            "other-chat".into(),
            RunningChat {
                history: History::default(),
                turn: "first".into(),
                diff: String::new(),
                workspace: String::new(),
                inherited: Choice::default(),
            },
        );
        app.sync_completion_watch();
        assert!(app.watching_completions);
        app.probe_running_completions();
        let request = app.seq;
        assert!(
            matches!(app.pending.get(&request), Some(Pending::CompletionWatch(chat, id)) if chat == "other-chat" && id == "first")
        );
        app.probe_running_completions();
        assert_eq!(app.seq, request);
        app.response(request, &json!({"result":{"data":[finished("first")]}}));
        assert_eq!(alerts.get(), 1);
        assert!(!app.background.contains_key("other-chat"));
        assert!(app.completed_chats.remove("other-chat"));
        app.rows.push(("other-chat".into(), "Other chat".into()));
        app.event(json!({"method":"turn/completed","params":{"threadId":"other-chat","turn":finished("first")}}));
        assert!(!app.completed_chats.contains("other-chat"));
        assert_eq!(alerts.get(), 1);
        for id in ["second", "third"] {
            app.event(json!({"method":"turn/completed","params":{"threadId":"other-chat","turn":finished(id)}}));
            assert!(app.completed_chats.contains("other-chat"));
        }
        assert_eq!(app.finished_turns.len(), 3);
        assert_eq!(alerts.get(), 3);
        app.sync_completion_watch();
        assert!(!app.watching_completions);
        app.event(json!({"method":"turn/started","params":{"threadId":app.selected,"turn":{"id":"queued"}}}));
        app.submit_follow_up("Next question".into());
        assert_eq!(app.queued_count(), 1);
        app.event(json!({"method":"turn/completed","params":{"threadId":app.selected,"turn":finished("queued")}}));
        assert!(app.busy);
        assert!(!app.completed_chats.contains(&app.selected));
        assert_eq!(alerts.get(), 4);
        app.event(json!({"method":"turn/completed","params":{"threadId":app.selected,"turn":finished("queued")}}));
        assert_eq!(alerts.get(), 4);
        app.event(json!({"method":"turn/completed","params":{"threadId":app.selected,"turn":{"id":"stopped","status":"interrupted"}}}));
        assert_eq!(alerts.get(), 4);
        settings.general.notifications = theme::CompletionAlerts::Off;
        theme::test_palette(settings);
        app.event(json!({"method":"turn/completed","params":{"threadId":"other-chat","turn":finished("muted")}}));
        assert_eq!(alerts.get(), 4);
        DestroyWindow(w);
    }
}

impl App {
    fn running_turn(&self, chat: &str) -> Option<&str> {
        let turn = if chat == self.selected && self.busy {
            &self.live_turn
        } else {
            &self.background.get(chat)?.turn
        };
        (!turn.is_empty()).then_some(turn.as_str())
    }

    pub(super) fn turn_already_finished(&self, chat: &str, turn: &str) -> bool {
        !turn.is_empty() && self.finished_turns.iter().any(|(c, t)| c == chat && t == turn)
    }

    pub(super) fn accept_turn_completion(&mut self, chat: &str, turn: &str) -> bool {
        if turn.is_empty() {
            return true;
        }
        if self
            .running_turn(chat)
            .is_some_and(|running| running != turn)
            || self.turn_already_finished(chat, turn)
        {
            return false;
        }
        if self.finished_turns.len() == 128 {
            self.finished_turns.pop_front();
        }
        self.finished_turns.push_back((chat.into(), turn.into()));
        true
    }

    pub(super) fn sync_completion_watch(&mut self) {
        let watch = self.online
            && !self.extra.scheduled_window
            && (self.busy || !self.background.is_empty());
        if watch != self.watching_completions {
            unsafe {
                if watch {
                    self.watching_completions =
                        SetTimer(self.w, COMPLETION_WATCH_TIMER, 5000, None) != 0;
                } else {
                    KillTimer(self.w, COMPLETION_WATCH_TIMER);
                    self.watching_completions = false;
                }
            }
        }
    }

    pub(super) fn probe_running_completions(&mut self) {
        if !self.watching_completions {
            return;
        }
        let runs: Vec<_> = std::iter::once(self.selected.as_str())
            .chain(self.background.keys().map(String::as_str))
            .filter_map(|chat| {
                let turn = self.running_turn(chat)?;
                let requested = self.pending.values().any(|request| match request {
                    Pending::CompletionWatch(c, t) | Pending::Completion(c, _, t) => {
                        c == chat && t == turn
                    }
                    _ => false,
                });
                (!requested).then(|| (chat.to_owned(), turn.to_owned()))
            })
            .collect();
        for (chat, turn) in runs {
            self.req(
                Pending::CompletionWatch(chat.clone(), turn),
                "thread/turns/list",
                json!({"threadId":chat,"sortDirection":"desc","itemsView":"notLoaded","limit":3}),
            );
        }
    }

    pub(super) fn apply_watched_completion(&mut self, chat: &str, expected: &str, result: &Value) {
        if self.running_turn(chat) != Some(expected) {
            return;
        }
        if let Some(turn) = entries(&result["data"]).find(|turn| {
            strv(turn, "id") == expected
                && matches!(strv(turn, "status"), "completed" | "interrupted" | "failed")
        }) {
            self.event(json!({"method":"turn/completed","params":{"threadId":chat,"turn":turn}}));
        }
    }

    pub(super) fn check_saved_completion(&mut self, turn: &str) {
        if !self.online
            || self.selected.is_empty()
            || self.loading
            || self.extra.scheduled_window
            || self.pending.values().any(|p| {
                matches!(p, Pending::Completion(chat, epoch, id)
                if chat == &self.selected && *epoch == self.history_epoch && id == turn)
            })
        {
            return;
        }
        self.req(
            Pending::Completion(self.selected.clone(), self.history_epoch, turn.into()),
            "thread/turns/list",
            json!({"threadId":self.selected,"sortDirection":"desc","itemsView":"full","limit":if turn.is_empty() {1} else {3}}),
        );
    }

    pub(super) fn apply_saved_completion(&mut self, expected: &str, result: &Value) {
        let Some(turn) =
            entries(&result["data"]).find(|t| expected.is_empty() || strv(t, "id") == expected)
        else {
            return;
        };
        if turn["status"] != "completed" {
            return;
        }
        let id = strv(turn, "id");
        if self.busy && !id.is_empty() && self.live_turn == id {
            // The server finished while this window missed the live completion event.
            self.event(
                json!({"method":"turn/completed","params":{"threadId":self.selected,"turn":turn}}),
            );
        }
        self.dirty |= self.history.restore_saved_reply(turn, !self.busy);
    }
}

impl History {
    fn restore_saved_reply(&mut self, turn: &Value, allow_append: bool) -> bool {
        let items = &turn["items"];
        let Some(answer) = entries(items)
            .filter(|i| i["type"] == "agentMessage" && !strv(i, "text").is_empty())
            .filter(|i| matches!(strv(i, "phase"), "" | "finalAnswer" | "final_answer"))
            .last()
        else {
            return false;
        };
        let id = strv(answer, "id");
        if id.is_empty() {
            return false;
        }
        if self.messages.iter().any(|row| row.0 == id && row.2 == strv(answer, "text")) {
            let turn_id = strv(turn, "id");
            if !turn_id.is_empty() && !self.reply_turns.contains_key(id) {
                self.reply_turns.insert(id.into(), turn_id.into());
                return true;
            }
            return false;
        }
        let placeholder = format!("activity:{}", strv(turn, "id"));
        let belongs = |row: &(String, String, String)| {
            row.0 == placeholder || entries(items).any(|item| strv(item, "id") == row.0)
        };
        let position = self.messages.iter().position(belongs);
        if position.is_none() && !allow_append {
            return false;
        }
        // Rebuild only this turn. Keep loaded older pages, later live output and the reading position.
        let saved = History::from_turns([turn]);
        let insert = position.unwrap_or(self.messages.len());
        self.messages.retain(|row| !belongs(row));
        self.messages.splice(insert..insert, saved.messages);
        self.reply_turns.extend(saved.reply_turns);
        let previous = self.work.remove(&placeholder);
        for (id, mut summary) in saved.work {
            summary.expanded = self
                .work
                .get(&id)
                .or(previous.as_ref())
                .is_some_and(|w| w.expanded);
            self.work.insert(id, summary);
        }
        self.async_questions.extend(saved.async_questions);
        self.question_answers.extend(saved.question_answers);
        self.prompt_images.extend(saved.prompt_images);
        true
    }
}
