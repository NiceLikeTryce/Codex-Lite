use super::*;

pub const BUTTON: i32 = 2281;
pub const OPEN: u32 = WM_APP + 87;

impl App {
    pub fn fetch_archive(&mut self, pane: H, cursor: Option<&str>) {
        if !self.online
            || self
                .settings
                .as_ref()
                .is_none_or(|(window, ..)| *window != pane)
        {
            return;
        }
        if self
            .pending
            .values()
            .any(|request| matches!(request, Pending::Archived(window) if *window == pane))
        {
            return;
        }
        self.req(
            Pending::Archived(pane),
            "thread/list",
            json!({"archived":true,"currentAccountOnly":true,"modelProviders":[],"sortKey":"updated_at","limit":15,"cursor":cursor}),
        );
    }

    pub unsafe fn archive_reply(&mut self, pane: H, result: &Value) {
        if self
            .settings
            .as_ref()
            .is_none_or(|(window, ..)| *window != pane)
        {
            return;
        }
        let button = GetDlgItem(pane, BUTTON);
        if IsWindowVisible(button) == 0 {
            return;
        }
        if let Some(error) = result["error"]["message"].as_str() {
            MessageBoxW(
                pane,
                wide(error).as_ptr(),
                wide("Archived chats").as_ptr(),
                MB_OK | MB_ICONWARNING,
            );
            return;
        }
        let page = &result["result"];
        let rows: Vec<_> = entries(&page["data"])
            .take(15)
            .filter_map(|thread| {
                let id = thread["id"].as_str().filter(|id| !id.is_empty())?;
                let mut caption: String = label(thread).chars().take(58).collect();
                let project = strv(thread, "projectId");
                let folder = Path::new(strv(thread, "cwd"))
                    .file_name()
                    .and_then(|v| v.to_str());
                if let Some(context) = self
                    .project_names
                    .get(project)
                    .map(String::as_str)
                    .or(folder)
                {
                    caption.push_str(" · ");
                    caption.extend(context.chars().take(28));
                }
                if let Some(date) = thread["updatedAt"].as_i64().and_then(footer::date) {
                    caption.push_str(" · ");
                    caption.push_str(&date);
                }
                Some((id, caption))
            })
            .collect();
        let next = page["nextCursor"]
            .as_str()
            .filter(|cursor| !cursor.is_empty());
        let picked = chatmenu::themed_popup(pane, button, self.font, 0, |menu| {
            let heading = if rows.is_empty() {
                "No archived chats"
            } else {
                "Choose a chat to restore"
            };
            chatmenu::add_row(menu, 100, heading, "", true, 0);
            for (i, (_, name)) in rows.iter().enumerate() {
                chatmenu::add_row(menu, i + 1, name, "", false, 0);
            }
            if next.is_some() {
                chatmenu::add_row(menu, 101, "Next page…", "›", false, 0);
            }
        });
        if picked == 101 {
            self.fetch_archive(pane, next);
        } else if let Some((id, title)) = picked.checked_sub(1).and_then(|i| rows.get(i)) {
            let question = format!("Restore this chat to your sidebar?\r\n\r\n{title}");
            if MessageBoxW(
                pane,
                wide(&question).as_ptr(),
                wide("Restore archived chat").as_ptr(),
                MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
            ) == IDYES
            {
                self.req(
                    Pending::Unarchived(pane),
                    "thread/unarchive",
                    json!({"threadId":id}),
                );
            }
        }
    }

    pub unsafe fn unarchive_reply(&mut self, pane: H, reply: &Value) {
        let error = reply["error"]["message"].as_str();
        if error.is_none() {
            self.refresh(false);
        }
        if self
            .settings
            .as_ref()
            .is_some_and(|(window, ..)| *window == pane)
        {
            let message = error.unwrap_or("Chat restored to the sidebar.");
            MessageBoxW(
                pane,
                wide(message).as_ptr(),
                wide("Archived chats").as_ptr(),
                MB_OK
                    | if error.is_some() {
                        MB_ICONWARNING
                    } else {
                        MB_ICONINFORMATION
                    },
            );
        }
    }
}
