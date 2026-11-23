use super::*;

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

impl App {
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
        if id.is_empty()
            || self
                .messages
                .iter()
                .any(|row| row.0 == id && row.2 == strv(answer, "text"))
        {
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
