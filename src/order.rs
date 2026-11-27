use super::*;
use std::{collections::HashMap, fs, io, path::PathBuf, sync::OnceLock};

pub fn drag_message() -> u32 {
    static MSG: OnceLock<u32> = OnceLock::new();
    *MSG.get_or_init(|| unsafe { RegisterWindowMessageW(wide("commctrl_DragListMsg").as_ptr()) })
}
fn order_path() -> io::Result<PathBuf> {
    Ok(paths::chat_settings()?.join(if cfg!(test) {
        format!("sidebar-order-test-{}.json", std::process::id())
    } else {
        "sidebar-order.json".to_string()
    }))
}
pub fn load() -> Vec<String> {
    if let Some(order) = Groups::load().order {
        return order;
    }
    order_path()
        .ok()
        .and_then(|p| fs::read(p).ok())
        .and_then(|buf| serde_json::from_slice(&buf).ok())
        .unwrap_or_default()
}
pub fn apply(rows: &mut [(String, String)], order: &[String]) {
    if order.is_empty() {
        return;
    }
    let ranks: HashMap<&str, usize> = order
        .iter()
        .enumerate()
        .map(|(i, id)| (id.as_str(), i))
        .collect();
    rows.sort_by_key(|(id, _)| ranks.get(id.as_str()).copied().unwrap_or(usize::MAX));
}
// Reorder visible IDs while preserving positions reserved for unloaded pages.
fn merge(old: &[String], rows: &[(String, String)]) -> Vec<String> {
    let visible: std::collections::HashSet<_> = rows.iter().map(|r| &r.0).collect();
    let mut ids = rows.iter().map(|r| r.0.clone());
    let mut out = Vec::new();
    for id in old {
        if visible.contains(id) {
            if let Some(next) = ids.next() {
                out.push(next)
            }
        } else {
            out.push(id.clone())
        }
    }
    out.extend(ids);
    out
}
pub const PINNED: isize = -2;
pub const OTHER: isize = -3;
const FIRST_PROJECT: isize = -4;
const WORKING: isize = 1 << (isize::BITS - 2);
const COMPLETE: isize = 1 << (isize::BITS - 3);
const ACTIVITY_MASK: isize = WORKING | COMPLETE;
const SEARCH_HIT: isize = 1 << (isize::BITS - 4);

pub fn search_hit_index(row: isize) -> Option<usize> {
    (row >= 0 && row & SEARCH_HIT != 0).then(|| (row & !SEARCH_HIT) as usize)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Activity {
    Idle,
    Working,
    Complete,
}
pub fn is_group(item: isize) -> bool {
    item <= PINNED
}
pub const TOGGLE_GROUP: u32 = WM_APP + 12;
pub const FOCUS_COMPOSER: u32 = WM_APP + 94;
#[derive(Clone)]
pub struct Groups {
    pub pins: Vec<String>,
    pub closed: [bool; 2],
    closed_projects: std::collections::HashSet<String>,
    order: Option<Vec<String>>,
}
impl Default for Groups {
    fn default() -> Self {
        Self {
            pins: vec![],
            closed: [false, true],
            closed_projects: Default::default(),
            order: None,
        }
    }
}
impl Groups {
    fn path() -> io::Result<PathBuf> {
        Ok(order_path()?.with_file_name(if cfg!(test) {
            format!("groups-test-{}.json", std::process::id())
        } else {
            "sidebar-groups.json".into()
        }))
    }
    pub fn load() -> Self {
        if let Some(v) = Self::path()
            .ok()
            .and_then(|p| fs::read(p).ok())
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        {
            return Self {
                pins: entries(&v["pins"])
                    .filter_map(|s| s.as_str().map(str::to_owned))
                    .collect(),
                closed: [
                    v["pinnedClosed"] == true,
                    v["otherClosed"].as_bool().unwrap_or(true),
                ],
                order: serde_json::from_value(v["order"].clone()).ok(),
                closed_projects: serde_json::from_value(v["closedProjects"].clone())
                    .unwrap_or_default(),
            };
        }
        let mut groups = Self::default();
        if !cfg!(test) {
            let home = std::env::var_os("CODEX_HOME")
                .map(PathBuf::from)
                .or_else(|| {
                    std::env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join(".codex"))
                });
            if let Some(v) = home
                .and_then(|p| fs::read(p.join(".codex-global-state.json")).ok())
                .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            {
                groups.pins = entries(&v["pinned-thread-ids"])
                    .filter_map(|s| s.as_str().map(str::to_owned))
                    .collect();
            }
        }
        groups
    }
    fn save(&self) -> io::Result<()> {
        let dest = Self::path()?;
        fs::create_dir_all(dest.parent().unwrap())?;
        let tmp = dest.with_extension(format!("{}.tmp", std::process::id()));
        fs::write(
            &tmp,
            json!({"pins":self.pins,"order":self.order,"pinnedClosed":self.closed[0],"otherClosed":self.closed[1],"closedProjects":self.closed_projects})
                .to_string(),
        )?;
        fs::rename(tmp, dest)
    }
}
pub unsafe fn item(list: H, index: isize) -> isize {
    row_data(list, index).0
}

pub unsafe fn row_data(list: H, index: isize) -> (isize, Activity) {
    let data = if index < 0 {
        -1
    } else {
        SendMessageW(list, LB_GETITEMDATA, index as usize, 0)
    };
    if data < 0 {
        return (data, Activity::Idle);
    }
    let activity = match data & ACTIVITY_MASK {
        WORKING => Activity::Working,
        COMPLETE => Activity::Complete,
        _ => Activity::Idle,
    };
    (data & !ACTIVITY_MASK, activity)
}

pub unsafe fn row_at(list: H, point: isize) -> Option<isize> {
    let hit = SendMessageW(list, LB_ITEMFROMPOINT, 0, point);
    if hit >> 16 != 0 {
        return None;
    }
    let row = hit & 65535;
    let mut rect: RECT = zeroed();
    let y = (point >> 16) as i16 as i32;
    (SendMessageW(list, LB_GETITEMRECT, row as usize, &mut rect as *mut _ as isize) >= 0
        && (rect.top..rect.bottom).contains(&y))
        .then_some(row)
}
pub unsafe extern "system" fn group_keys(
    h: H,
    m: u32,
    w: usize,
    l: isize,
    id: usize,
    _data: usize,
) -> isize {
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass};
    if m == WM_RBUTTONUP {
        let mut point = POINT {
            x: l as i16 as i32,
            y: (l >> 16) as i16 as i32,
        };
        ClientToScreen(h, &mut point);
        let screen = (point.x as u16 as isize) | ((point.y as u16 as isize) << 16);
        PostMessageW(GetParent(h), WM_CONTEXTMENU, h as usize, screen);
        return 0;
    }
    if m == WM_CONTEXTMENU {
        PostMessageW(GetParent(h), WM_CONTEXTMENU, h as usize, l);
        return 0;
    }
    if m == WM_LBUTTONUP {
        let selected = SendMessageW(h, LB_GETCURSEL, 0, 0);
        let row = item(h, selected);
        if row >= 0 && row_at(h, l) == Some(selected) {
            PostMessageW(GetParent(h), FOCUS_COMPOSER, h as usize, row);
        }
    }
    let index = match m {
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => row_at(h, l).unwrap_or(-1),
        WM_KEYDOWN if matches!(w, 13 | 32 | 37 | 39) => SendMessageW(h, LB_GETCURSEL, 0, 0),
        _ => -1,
    };
    let data = item(h, index);
    if is_group(data) {
        SetFocus(h);
        PostMessageW(
            GetParent(h),
            TOGGLE_GROUP,
            if m == WM_KEYDOWN { w } else { 0 },
            data,
        );
        return 0;
    }
    if m == WM_NCDESTROY {
        RemoveWindowSubclass(h, Some(group_keys), id);
    }
    DefSubclassProc(h, m, w, l)
}
impl App {
    fn change_groups(&mut self, new: Groups, focus: Option<isize>) {
        if let Err(e) = new.save() {
            self.info(&format!("Could not save sidebar: {e}"));
            return;
        }
        self.groups = new;
        self.rebuild_sidebar(focus, true);
    }
    pub fn toggle_group(&mut self, section: isize, key: usize) {
        let mut next = self.groups.clone();
        let should_close = |closed: bool| match key {
            37 => true,
            39 => false,
            _ => !closed,
        };
        match section {
            PINNED => next.closed[0] = should_close(next.closed[0]),
            OTHER => next.closed[1] = should_close(next.closed[1]),
            n if n <= FIRST_PROJECT => {
                let projects = self.sidebar_projects();
                let Some(id) = projects.get((FIRST_PROJECT - n) as usize) else {
                    return;
                };
                if should_close(next.closed_projects.contains(*id)) {
                    next.closed_projects.insert((*id).to_owned());
                } else {
                    next.closed_projects.remove(*id);
                }
            }
            _ => return,
        }
        self.change_groups(next, Some(section));
    }
    pub unsafe fn pin_menu(&mut self, position: isize) {
        let mut pt = POINT {
            x: (position as i16) as i32,
            y: ((position >> 16) as i16) as i32,
        };
        let index = if position == -1 {
            let i = SendMessageW(self.list, LB_GETCURSEL, 0, 0);
            let mut r: RECT = zeroed();
            SendMessageW(
                self.list,
                LB_GETITEMRECT,
                i as usize,
                &mut r as *mut _ as isize,
            );
            pt = POINT {
                x: r.left + 16,
                y: r.bottom,
            };
            ClientToScreen(self.list, &mut pt);
            i
        } else {
            LBItemFromPt(self.list, pt, 0) as isize
        };
        let Some((id, title)) = self.rows.get(item(self.list, index) as usize).cloned() else {
            return;
        };
        let pinned = self.groups.pins.contains(&id);
        let busy = self.chat_running(&id);
        let choice = chatmenu::popup_at(self.w, pt, 0, 0, |menu| {
            let pin = if pinned { "Unpin chat" } else { "Pin chat" };
            chatmenu::add_icon_row(menu, 1, pin, appearance::MenuIcon::Pin, false, 0);
            chatmenu::add_row(menu, 2, "Rename chat…", "✎", busy, 0);
        });
        match choice {
            1 => self.toggle_pin(&id),
            2 if !busy => self.rename_from_sidebar(&id, &title),
            _ => {}
        }
    }
    pub fn toggle_pin(&mut self, id: &str) {
        let mut next = self.groups.clone();
        if next.pins.iter().any(|p| p == id) {
            next.pins.retain(|p| p != id)
        } else {
            next.pins.push(id.to_owned());
            next.closed[0] = false
        }
        self.change_groups(next, None);
    }
    fn sidebar_projects(&self) -> Vec<&str> {
        let mut projects = self
            .rows
            .iter()
            .filter(|(id, _)| !self.groups.pins.contains(id))
            .filter_map(|(id, _)| self.chat_projects.get(id).map(String::as_str))
            .filter(|id| self.project_names.contains_key(*id))
            .collect::<Vec<_>>();
        projects.sort_unstable();
        projects.dedup();
        projects.sort_by_key(|id| self.project_names.get(*id).map(|name| name.to_lowercase()));
        projects
    }

    pub fn rebuild_list(&self) {
        self.rebuild_sidebar(None, false);
    }

    fn rebuild_sidebar(&self, focus: Option<isize>, structural: bool) {
        unsafe {
            let top = SendMessageW(self.list, LB_GETTOPINDEX, 0, 0);
            let query = text(self.search).trim().to_lowercase();
            let visible = GetWindowLongPtrW(self.list, GWL_STYLE) & WS_VISIBLE as isize != 0;
            scrollbar::begin_update(self.list, structural);
            if visible {
                SendMessageW(self.list, WM_SETREDRAW, 0, 0);
            }
            SendMessageW(self.list, LB_RESETCONTENT, 0, 0);
            SendMessageW(self.list, LB_SETITEMHEIGHT, 0, if query.is_empty() { 39 } else { 48 });
            let add = |name: &str, data: isize| {
                let i = SendMessageW(self.list, LB_ADDSTRING, 0, wide(name).as_ptr() as isize);
                SendMessageW(self.list, LB_SETITEMDATA, i as usize, data);
                i
            };
            let add_chat = |index: usize, id: &str, title: &str| {
                let status = if self.chat_running(id) {
                    WORKING
                } else if self.completed_chats.contains(id) {
                    COMPLETE
                } else {
                    0
                };
                let display = self.remote_matches.get(id).filter(|snippet| !snippet.is_empty())
                    .filter(|_| !query.is_empty()).map(|snippet| format!("{title}\n{snippet}"));
                let i = add(display.as_deref().unwrap_or(title), index as isize | status);
                if id == self.selected && query.is_empty() {
                    SendMessageW(self.list, LB_SETCURSEL, i as usize, 0);
                }
            };
            if !query.is_empty() {
                let mut count = 0;
                for (index, (id, title)) in self.rows.iter().enumerate() {
                    let project_matches = self
                        .chat_projects
                        .get(id)
                        .and_then(|project| self.project_names.get(project))
                        .is_some_and(|project| project.to_lowercase().contains(&query));
                    if title.to_lowercase().contains(&query)
                        || project_matches
                        || self.remote_matches.contains_key(id)
                    {
                        add_chat(index, id, title);
                        count += 1;
                        if id == &self.selected {
                            for (index, hit) in self.search_occurrences.iter().enumerate() {
                                add(&format!("  {}", hit.snippet), SEARCH_HIT | index as isize);
                            }
                        }
                    }
                }
                if count == 0 {
                    add("No matching chats", -1);
                }
            } else {
                let projects = self.sidebar_projects();
                let group = |name: &str, tag, closed: bool| {
                    add(&format!("{}   {name}", if closed { "▸" } else { "▾" }), tag);
                };
                group("Pinned", PINNED, self.groups.closed[0]);
                if !self.groups.closed[0] {
                    for (index, (id, title)) in self
                        .rows
                        .iter()
                        .enumerate()
                        .filter(|(_, (id, _))| self.groups.pins.contains(id))
                    {
                        add_chat(index, id, title);
                    }
                }
                for (group_index, project) in projects.iter().enumerate() {
                    let closed = self.groups.closed_projects.contains(*project);
                    group(
                        &self.project_names[*project],
                        FIRST_PROJECT - group_index as isize,
                        closed,
                    );
                    if !closed {
                        for (index, (id, title)) in
                            self.rows.iter().enumerate().filter(|(_, (id, _))| {
                                !self.groups.pins.contains(id)
                                    && self.chat_projects.get(id).map(String::as_str)
                                        == Some(*project)
                            })
                        {
                            add_chat(index, id, title);
                        }
                    }
                }
                group("Other", OTHER, self.groups.closed[1]);
                if !self.groups.closed[1] {
                    for (index, (id, title)) in
                        self.rows.iter().enumerate().filter(|(_, (id, _))| {
                            !self.groups.pins.contains(id)
                                && !self
                                    .chat_projects
                                    .get(id)
                                    .is_some_and(|project| self.project_names.contains_key(project))
                        })
                    {
                        add_chat(index, id, title);
                    }
                }
            }
            SendMessageW(self.list, LB_SETTOPINDEX, top.max(0) as usize, 0);
            if let Some(section) = focus {
                if let Some(index) = (0..SendMessageW(self.list, LB_GETCOUNT, 0, 0))
                    .find(|&index| item(self.list, index) == section)
                {
                    SendMessageW(self.list, LB_SETCARETINDEX, index as usize, 0);
                }
            }
            if structural {
                self.resize_sidebar_list();
            }
            if visible {
                SendMessageW(self.list, WM_SETREDRAW, 1, 0);
            }
            scrollbar::end_update(self.list);
            InvalidateRect(self.list, std::ptr::null(), 0);
            appearance::invalidate_sidebar_toggle(self.w);
        }
    }
    pub fn drop_row(&mut self, from: usize, target: isize, after: bool) {
        if self.starting_turn() || from >= self.rows.len() || target == from as isize {
            return;
        }
        let (pin, mut dest) = match target {
            OTHER if !after => (
                true,
                self.rows
                    .iter()
                    .rposition(|row| self.groups.pins.contains(&row.0))
                    .map_or(0, |index| index + 1),
            ),
            PINNED | OTHER => {
                let pin = target == PINNED;
                let dest = self
                    .rows
                    .iter()
                    .position(|r| self.groups.pins.contains(&r.0) == pin)
                    .unwrap_or(self.rows.len());
                (pin, dest)
            }
            n if n >= 0 && (n as usize) < self.rows.len() => (
                self.groups.pins.contains(&self.rows[n as usize].0),
                n as usize + usize::from(after),
            ),
            _ => return,
        };
        let mut rows = self.rows.clone();
        let row = rows.remove(from);
        let mut groups = self.groups.clone();
        groups.pins.retain(|id| id != &row.0);
        if pin {
            groups.pins.push(row.0.clone())
        }
        groups.closed[if pin { 0 } else { 1 }] = false;
        if from < dest {
            dest -= 1
        }
        rows.insert(dest, row);
        let order = merge(&self.order, &rows);
        groups.order = Some(order.clone());
        if let Err(e) = groups.save() {
            self.info(&format!("Could not save sidebar: {e}"));
            return;
        }
        self.order = order;
        self.groups = groups;
        self.rows = rows;
        self.rebuild_sidebar(None, true);
    }
    pub unsafe fn drag(&mut self, info: &DRAGLISTINFO) -> isize {
        if info.hWnd != self.list || self.starting_turn() {
            return 0;
        }
        let target = LBItemFromPt(
            self.list,
            info.ptCursor,
            (info.uNotification == DL_DRAGGING) as i32,
        );
        let data = item(self.list, target as isize);
        let mut bounds: RECT = zeroed();
        let mut pt = info.ptCursor;
        ScreenToClient(self.list, &mut pt);
        let after = target >= 0
            && SendMessageW(
                self.list,
                LB_GETITEMRECT,
                target as usize,
                &mut bounds as *mut _ as isize,
            ) != -1
            && pt.y >= (bounds.top + bounds.bottom) / 2;
        match info.uNotification {
            DL_BEGINDRAG => {
                self.drag_id = self.rows.get(data as usize).map(|r| r.0.clone());
                self.drag_id.is_some() as isize
            }
            DL_DRAGGING => {
                DrawInsert(
                    self.w,
                    self.list,
                    if target < 0 {
                        -1
                    } else {
                        target + i32::from(after)
                    },
                );
                if data != -1 {
                    DL_MOVECURSOR as isize
                } else {
                    DL_STOPCURSOR as isize
                }
            }
            DL_DROPPED | DL_CANCELDRAG => {
                DrawInsert(self.w, self.list, -1);
                let from = self
                    .drag_id
                    .take()
                    .and_then(|id| self.rows.iter().position(|r| r.0 == id));
                if info.uNotification == DL_DROPPED {
                    if let Some(i) = from {
                        self.drop_row(i, data, after)
                    }
                }
                0
            }
            _ => 0,
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn moving_row_persists_without_changing_open_chat() {
        unsafe {
            let w = CreateWindowExW(
                0,
                wide("STATIC").as_ptr(),
                wide("order test").as_ptr(),
                WS_OVERLAPPED,
                0,
                0,
                900,
                660,
                0,
                0,
                GetModuleHandleW(std::ptr::null()),
                std::ptr::null(),
            );
            let mut app = App::new(w, Server::launch(0).unwrap());
            app.rows = vec![
                ("first".into(), "First".into()),
                ("second".into(), "Second".into()),
            ];
            app.selected = "second".into();
            app.rebuild_list();
            app.drop_row(1, 0, false);
            assert_eq!(app.selected, "second");
            assert_eq!(app.rows[0].0, "second");
            let stored = load();
            assert_eq!(stored, ["second", "first"]);
            assert_eq!(
                item(app.list, SendMessageW(app.list, LB_GETCURSEL, 0, 0)),
                0
            );
            app.groups.pins.push("first".into());
            app.rebuild_list();
            assert_eq!(item(app.list, 0), PINNED);
            assert_eq!(item(app.list, 1), 1);
            assert_eq!(item(app.list, 2), OTHER);
            app.toggle_group(PINNED, 37);
            assert_eq!(item(app.list, 1), OTHER);
            assert!(Groups::load().closed[0]);
            fs::remove_file(Groups::path().unwrap()).unwrap();
            let mut fresh = vec![
                ("first".into(), "First".into()),
                ("second".into(), "Second".into()),
            ];
            apply(&mut fresh, &stored);
            assert_eq!(fresh, app.rows);
            app.drop_row(0, PINNED, false);
            assert!(app.groups.pins.contains(&"second".into()));
            // Moving to a closed header expands it. A row targets its top or bottom half.
            let row = |app: &App, id: &str| app.rows.iter().position(|r| r.0 == id).unwrap();
            app.drop_row(row(&app, "second"), row(&app, "first") as isize, true);
            assert_eq!(app.rows[1].0, "second");
            app.drop_row(row(&app, "second"), OTHER, true);
            assert!(!app.groups.pins.contains(&"second".into()));
            assert!(!app.groups.closed[1]);
            app.drop_row(row(&app, "second"), OTHER, false);
            assert!(app.groups.pins.contains(&"second".into()));
            assert_eq!(app.selected, "second");
            assert_eq!(Groups::load().pins, app.groups.pins);
            fs::remove_file(Groups::path().unwrap()).unwrap();
            DestroyWindow(w);
        }
    }
    #[test]
    fn custom_order_survives_refresh_and_paging() {
        let mut rows = vec![("a".into(), "one".into()), ("b".into(), "two".into())];
        let old = vec!["a".into(), "other page".into(), "b".into()];
        rows.swap(0, 1);
        let saved = merge(&old, &rows);
        assert_eq!(saved, ["b", "other page", "a"]);
        rows.reverse();
        apply(&mut rows, &saved);
        assert_eq!(rows[0].0, "b");
    }
}
