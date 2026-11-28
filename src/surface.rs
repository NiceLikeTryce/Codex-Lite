//! Paint the transcript on a stationary sibling window. Only the underlying
//! Rich Edit scrolls; its scroll-copy operations cannot move the visible wallpaper.
use super::*;
use std::{
    cell::Cell,
    sync::OnceLock,
    time::{Duration, Instant},
};
use windows_sys::Win32::UI::{
    Input::KeyboardAndMouse::{
        GetCapture, ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
    },
    Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
};

const PRINT_TEXT: u32 = WM_APP + 71;
const SUBCLASS: usize = 71;
const SCROLL_TIMER: usize = 0x5343;
const AUTO_SCROLL_TIMER: usize = 0x5344;
const SCROLL_RESPONSE: f64 = 23.0;
const WHEEL_MODIFIERS: usize = 0x0c;
const LEFT_BUTTON: usize = 0x0001;

#[derive(Clone, Copy)]
pub struct ScrollMotion {
    window: H,
    position: f64,
    velocity: f64,
    target: f64,
    frame: Instant,
    moved: bool,
}

thread_local! {
    static PROMPT_IMAGES: RefCell<Option<PromptImages>> = const { RefCell::new(None) };
    static PICTURE_PRESSED: Cell<Option<(H, usize)>> = const { Cell::new(None) };
    static MOTION: Cell<Option<ScrollMotion>> = const { Cell::new(None) };
    static INLINE_HOVER: Cell<Option<(H, document::InlineTarget)>> = const { Cell::new(None) };
    static APPLYING_FRAME: Cell<bool> = const { Cell::new(false) };
    static PROMPT_ROWS: RefCell<Option<PromptRows>> = const { RefCell::new(None) };
    static PROMPT_HOVER: Cell<Option<(H, i32, i32)>> = const { Cell::new(None) };
    static COPY_PRESSED: Cell<Option<(H, MessageCopy)>> = const { Cell::new(None) };
    static MARGIN_PRESSED: Cell<H> = const { Cell::new(0) };
}

unsafe fn scroll_pos(edit: H) -> POINT {
    let mut point: POINT = zeroed();
    SendMessageW(
        edit,
        document::GET_SCROLL_POS,
        0,
        (&mut point as *mut POINT) as isize,
    );
    point
}

pub unsafe fn line_top(edit: H, line: isize) -> Option<i32> {
    let index = SendMessageW(edit, EM_LINEINDEX, usize::try_from(line).ok()?, 0);
    if index < 0 {
        return None;
    }
    let mut point: POINT = zeroed();
    SendMessageW(edit, EM_POSFROMCHAR, &mut point as *mut _ as usize, index);
    Some(point.y)
}

pub unsafe fn restore_line_top(edit: H, line: isize, top: i32) -> bool {
    let Some(current) = line_top(edit, line) else {
        return false;
    };
    let mut position = scroll_pos(edit);
    position.y = position
        .y
        .saturating_add(current.saturating_sub(top))
        .max(0);
    SendMessageW(
        edit,
        document::SET_SCROLL_POS,
        0,
        &position as *const _ as isize,
    );
    true
}

unsafe fn stop_motion(edit: H) {
    MOTION.with(|motion| {
        if motion.get().is_some_and(|active| active.window == edit) {
            motion.set(None);
            KillTimer(edit, SCROLL_TIMER);
        }
    });
}

pub unsafe fn pause_for_render(edit: H) -> Option<(Option<ScrollMotion>, POINT)> {
    let motion = MOTION.get().filter(|motion| motion.window == edit);
    if motion.is_none() && !AUTO_SCROLL.get().is_some_and(|auto| auto.window == edit) {
        return None;
    }
    let position = scroll_pos(edit);
    stop_motion(edit);
    Some((motion, position))
}

pub unsafe fn resume_after_render(edit: H, motion: Option<ScrollMotion>, previous: POINT) {
    let Some(mut motion) = motion else {
        if let Some(mut auto) = AUTO_SCROLL.get().filter(|auto| auto.window == edit) {
            auto.position = f64::from(scroll_pos(edit).y);
            auto.frame = Instant::now();
            AUTO_SCROLL.set(Some(auto));
        }
        return;
    };
    if IsWindowVisible(edit) == 0 || theme::client(|settings| settings.reduce_motion) {
        return;
    }
    let Some((_, limit)) = scroll_range(edit) else {
        return;
    };
    let now = scroll_pos(edit);
    let shift = f64::from(now.y) - f64::from(previous.y);
    motion.position = (motion.position + shift).clamp(0.0, f64::from(limit));
    motion.target = (motion.target + shift).clamp(0.0, f64::from(limit));
    if motion.position.round() != motion.target.round()
        && SetTimer(edit, SCROLL_TIMER, 10, None) != 0
    {
        MOTION.set(Some(motion));
    }
}

unsafe fn scroll_range(edit: H) -> Option<(u32, i32)> {
    let mut range: SCROLLINFO = zeroed();
    range.cbSize = std::mem::size_of::<SCROLLINFO>() as u32;
    range.fMask = SIF_RANGE | SIF_PAGE;
    if GetScrollInfo(edit, SB_VERT, &mut range) == 0 || range.nPage == 0 {
        return None;
    }
    let limit = range
        .nMax
        .saturating_sub(range.nPage.saturating_sub(1) as i32)
        .max(0);
    Some((range.nPage, limit))
}

unsafe fn start_motion(edit: H, wheel: usize) -> bool {
    if wheel & WHEEL_MODIFIERS != 0 || theme::client(|settings| settings.reduce_motion) {
        stop_motion(edit);
        return false;
    }
    let delta = (wheel >> 16) as i16 as i32;
    if delta == 0 {
        return false;
    }
    let mut lines = 3u32;
    SystemParametersInfoW(
        SPI_GETWHEELSCROLLLINES,
        0,
        (&mut lines as *mut u32).cast(),
        0,
    );
    if lines == 0 {
        return true;
    }
    let Some((page, upper_limit)) = scroll_range(edit) else {
        return false;
    };
    let y = scroll_pos(edit).y;
    let pixels_per_notch = if lines == u32::MAX {
        page as f64
    } else {
        lines as f64 * (theme::font_sizes().0 + 4) as f64
    };
    MOTION.with(|motion| {
        let previous = motion.get().filter(|active| active.window == edit);
        let now = Instant::now();
        let mut active = previous.unwrap_or(ScrollMotion {
            window: edit,
            position: f64::from(y),
            velocity: 0.0,
            target: f64::from(y),
            frame: now,
            moved: false,
        });
        let distance = -pixels_per_notch * f64::from(delta) / 120.0;
        active.retarget(distance, upper_limit);
        if active.target == active.position && active.velocity == 0.0 {
            stop_motion(edit);
            if delta > 0 && y == 0 {
                PostMessageW(GetParent(edit), HISTORY_UP, 0, 0);
            }
            return true;
        }
        if previous.is_none() && SetTimer(edit, SCROLL_TIMER, 10, None) == 0 {
            return false;
        }
        motion.set(Some(active));
        true
    })
}

impl ScrollMotion {
    fn retarget(&mut self, distance: f64, limit: i32) {
        if (self.target - self.position) * distance < 0.0 {
            self.target = self.position;
        }
        self.target = (self.target + distance).clamp(0.0, f64::from(limit));
        if (self.target - self.position) * self.velocity < 0.0 {
            self.velocity = 0.0;
        }
    }

    fn advance(&mut self, frame: Instant) -> bool {
        let elapsed = frame
            .duration_since(self.frame)
            .min(Duration::from_millis(55));
        let dt = elapsed.as_secs_f64();
        self.frame = frame;
        let offset = self.position - self.target;
        let carry = (self.velocity + SCROLL_RESPONSE * offset) * dt;
        let decay = (-SCROLL_RESPONSE * dt).exp();
        let next = (offset + carry) * decay;
        self.velocity = (self.velocity - SCROLL_RESPONSE * carry) * decay;
        let done = offset * next < 0.0 || (next.abs() < 0.15 && self.velocity.abs() < 3.0);
        self.position = if done {
            self.target
        } else {
            self.target + next
        };
        done
    }
}

#[cfg(test)]
#[test]
fn reversing_the_wheel_starts_in_the_new_direction_immediately() {
    let start = Instant::now();
    let mut motion = ScrollMotion {
        window: 0,
        position: 300.0,
        velocity: 0.0,
        target: 300.0,
        frame: start,
        moved: false,
    };
    motion.retarget(150.0, 600);
    motion.retarget(100.0, 600);
    assert_eq!(motion.target, 550.0);
    motion.advance(start + Duration::from_millis(16));
    assert!(motion.position > 300.0 && motion.velocity > 0.0);
    let before = motion.position;
    motion.retarget(-35.0, 600);
    assert_eq!(motion.target, before - 35.0);
    assert_eq!(motion.velocity, 0.0);
    motion.advance(start + Duration::from_millis(32));
    assert!(motion.position < before && motion.position > motion.target);
}

unsafe fn animate_scroll(edit: H) {
    let Some(mut motion) = MOTION
        .with(Cell::get)
        .filter(|active| active.window == edit)
    else {
        KillTimer(edit, SCROLL_TIMER);
        return;
    };
    let done = motion.advance(Instant::now());
    let y = motion.position.round() as i32;
    let mut position = scroll_pos(edit);
    if position.y != y {
        position.y = y;
        APPLYING_FRAME.set(true);
        SendMessageW(
            edit,
            document::SET_SCROLL_POS,
            0,
            (&position as *const POINT) as isize,
        );
        APPLYING_FRAME.set(false);
        if !motion.moved {
            motion.moved = true;
            PostMessageW(GetParent(edit), OUTPUT_SCROLLED, 0, 0);
        }
    }
    if done {
        stop_motion(edit);
        PostMessageW(GetParent(edit), OUTPUT_SCROLLED, 0, 0);
        if motion.target == 0.0 {
            PostMessageW(GetParent(edit), HISTORY_UP, 0, 0);
        }
    } else {
        MOTION.set(Some(motion));
    }
}

struct PromptRows {
    edit: H,
    scroll_y: i32,
    bounds: Vec<RECT>,
}

struct PromptImages {
    edit: H,
    anchors: Vec<(isize, Vec<images::Picture>)>,
    without_copy: Vec<usize>,
}

pub unsafe fn set_prompt_images(
    edit: H,
    picture_rows: Vec<Vec<images::Picture>>,
    without_copy: Vec<usize>,
) {
    let next = (!picture_rows.is_empty() || !without_copy.is_empty()).then(|| PromptImages {
        edit,
        anchors: document::image_anchors(edit, picture_rows.len())
            .into_iter()
            .map(|(index, character)| (character, picture_rows[index].clone()))
            .collect(),
        without_copy,
    });
    PROMPT_IMAGES.with(|active| *active.borrow_mut() = next);
    sync(edit);
}

fn has_transcript_images(edit: H) -> bool {
    PROMPT_IMAGES.with(|active| {
        active
            .borrow()
            .as_ref()
            .is_some_and(|images| images.edit == edit && !images.anchors.is_empty())
    })
}

unsafe fn transcript_pictures<T>(
    edit: H,
    client: RECT,
    mut visit: impl FnMut(&images::Picture, RECT) -> Option<T>,
) -> Option<T> {
    PROMPT_IMAGES.with(|active| {
        let active = active.borrow();
        let active = active.as_ref().filter(|images| images.edit == edit)?;
        for (character, row) in &active.anchors {
            let mut point: POINT = zeroed();
            SendMessageW(
                edit,
                EM_POSFROMCHAR,
                &mut point as *mut _ as usize,
                *character,
            );
            let top = point.y + document::PROMPT_IMAGE_TOP;
            let mut left = point.x;
            for image in row {
                let (width, height) = image.size();
                if top + height > client.top && top < client.bottom {
                    let bounds = RECT {
                        left,
                        top,
                        right: left + width,
                        bottom: top + height,
                    };
                    if let Some(result) = visit(image, bounds) {
                        return Some(result);
                    }
                }
                left += width + document::PROMPT_IMAGE_GAP;
            }
        }
        None
    })
}

unsafe fn draw_transcript_images(edit: H, dc: HDC, client: RECT) {
    let saved = SaveDC(dc);
    IntersectClipRect(dc, client.left, client.top, client.right, client.bottom);
    transcript_pictures::<()>(edit, client, |image, bounds| {
        match image {
            images::Picture::Prompt(image) => image.draw(dc, bounds),
            images::Picture::Generated {
                image,
                primary,
                selected,
                ..
            } => {
                let saved = SaveDC(dc);
                let corner = if *primary { 22 } else { 13 };
                let clip = CreateRoundRectRgn(
                    bounds.left,
                    bounds.top,
                    bounds.right + 1,
                    bounds.bottom + 1,
                    corner,
                    corner,
                );
                if clip != 0 {
                    ExtSelectClipRgn(dc, clip, RGN_AND);
                }
                let background = 0x002c2828;
                SetDCBrushColor(dc, background);
                FillRect(dc, &bounds, GetStockObject(DC_BRUSH));
                if let Some(preview) = image.preview(*primary) {
                    preview.draw(dc, bounds);
                }
                if *selected && clip != 0 {
                    SetDCBrushColor(dc, 0x00ffb073);
                    FrameRgn(dc, clip, GetStockObject(DC_BRUSH), 2, 2);
                }
                if clip != 0 {
                    DeleteObject(clip);
                }
                RestoreDC(dc, saved);
            }
        }
        None
    });
    RestoreDC(dc, saved);
}

pub(super) unsafe fn picture_action_at(edit: H, point: POINT) -> Option<usize> {
    let mut client = zeroed();
    SendMessageW(edit, EM_GETRECT, 0, &mut client as *mut RECT as isize);
    if !inside(client, point) {
        return None;
    }
    transcript_pictures(edit, client, |image, rect| match image {
        images::Picture::Generated { action, .. } if inside(rect, point) => Some(*action),
        _ => None,
    })
}

#[derive(Clone, Copy)]
struct AutoScroll {
    window: H,
    origin: i32,
    pointer: i32,
    position: f64,
    frame: Instant,
    moved: bool,
    requested_older: bool,
}

thread_local! {
    static AUTO_SCROLL: Cell<Option<AutoScroll>> = const { Cell::new(None) };
}

pub unsafe fn begin_autoscroll(edit: H, point: POINT) -> bool {
    if !scroll_range(edit).is_some_and(|(_, end)| end > 0) {
        return false;
    }
    stop_motion(edit);
    SetCapture(edit);
    if GetCapture() != edit || SetTimer(edit, AUTO_SCROLL_TIMER, 10, None) == 0 {
        if GetCapture() == edit {
            ReleaseCapture();
        }
        return false;
    }
    AUTO_SCROLL.set(Some(AutoScroll {
        window: edit,
        origin: point.y,
        pointer: point.y,
        position: f64::from(scroll_pos(edit).y),
        frame: Instant::now(),
        moved: false,
        requested_older: false,
    }));
    SetCursor(LoadCursorW(0, IDC_SIZENS));
    true
}

unsafe fn stop_autoscroll(edit: H) {
    if AUTO_SCROLL.get().is_some_and(|auto| auto.window == edit) {
        AUTO_SCROLL.set(None);
        KillTimer(edit, AUTO_SCROLL_TIMER);
        if GetCapture() == edit {
            ReleaseCapture();
        }
        PostMessageW(GetParent(edit), OUTPUT_SCROLLED, 0, 0);
    }
}

fn autoscroll_speed(offset: i32) -> f64 {
    let offset = f64::from(offset);
    let distance = (offset.abs() - 10.0).max(0.0);
    offset.signum() * (distance * (4.0 + distance / 80.0)).min(2400.0)
}

unsafe fn tick_autoscroll(edit: H) {
    let Some(mut auto) = AUTO_SCROLL.get().filter(|auto| auto.window == edit) else {
        KillTimer(edit, AUTO_SCROLL_TIMER);
        return;
    };
    let Some((_, limit)) = scroll_range(edit) else {
        stop_autoscroll(edit);
        return;
    };
    let now = Instant::now();
    let elapsed = now
        .duration_since(auto.frame)
        .min(Duration::from_millis(45))
        .as_secs_f64();
    auto.frame = now;
    let speed = autoscroll_speed(auto.pointer.saturating_sub(auto.origin));
    auto.position = (auto.position + elapsed * speed).clamp(0.0, f64::from(limit));
    let mut position = scroll_pos(edit);
    let y = auto.position.round() as i32;
    if y != position.y {
        position.y = y;
        APPLYING_FRAME.set(true);
        SendMessageW(
            edit,
            document::SET_SCROLL_POS,
            0,
            &position as *const POINT as isize,
        );
        APPLYING_FRAME.set(false);
        if !auto.moved {
            auto.moved = true;
            PostMessageW(GetParent(edit), OUTPUT_SCROLLED, 0, 0);
        }
    }
    if speed < 0.0 && auto.position == 0.0 && !auto.requested_older {
        auto.requested_older = true;
        PostMessageW(GetParent(edit), HISTORY_UP, 0, 0);
    } else if auto.position > 0.0 || speed >= 0.0 {
        auto.requested_older = false;
    }
    AUTO_SCROLL.set(Some(auto));
}

#[cfg(test)]
#[test]
fn middle_scroll_has_a_dead_zone_and_caps_speed() {
    assert_eq!(autoscroll_speed(10), 0.0);
    assert_eq!(autoscroll_speed(-10), 0.0);
    assert!(autoscroll_speed(80) > autoscroll_speed(40));
    assert_eq!(autoscroll_speed(-80), -autoscroll_speed(80));
    assert_eq!(autoscroll_speed(i32::MAX), 2400.0);
}

unsafe fn blank_margin(edit: H, point: POINT) -> bool {
    let mut format: RECT = zeroed();
    SendMessageW(edit, EM_GETRECT, 0, (&mut format as *mut RECT) as isize);
    if point.x < format.left || point.x >= format.right {
        return true;
    }
    let Some(scroll_at_paint) = PROMPT_ROWS.with(|rows| {
        rows.borrow()
            .as_ref()
            .filter(|painted| painted.edit == edit)
            .map(|painted| painted.scroll_y)
    }) else {
        return false;
    };
    let y = point.y + scroll_pos(edit).y - scroll_at_paint;
    PROMPT_ROWS.with(|rows| {
        rows.borrow().as_ref().is_some_and(|painted| {
            painted.edit == edit
                && painted.bounds.iter().any(|row| {
                    point.x < row.left + document::PROMPT_CONTENT_INSET
                        && y >= row.top
                        && y < row.bottom
                })
        })
    })
}

fn inside(rect: RECT, point: POINT) -> bool {
    point.x >= rect.left && point.x < rect.right && point.y >= rect.top && point.y < rect.bottom
}

pub(super) unsafe fn text_cursor_at(edit: H, point: POINT, inline: bool) -> *const u16 {
    if inline || copy_button(edit, point).is_some_and(|button| inside(button, point)) {
        IDC_HAND
    } else if blank_margin(edit, point) {
        IDC_ARROW
    } else if document::blue_text_at(edit, point) {
        IDC_HAND
    } else {
        IDC_IBEAM
    }
}

pub(super) unsafe fn copy_button(edit: H, point: POINT) -> Option<RECT> {
    message_copy_target(edit, point).map(|(bounds, _)| bounds)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MessageCopy {
    Prompt(usize),
    Reply(usize),
    Branch(usize),
}

fn branch_bounds(copy: RECT) -> RECT {
    RECT {
        left: copy.right + 4,
        right: copy.right + 4 + document::PROMPT_COPY_WIDTH,
        ..copy
    }
}

unsafe fn message_copy_target(edit: H, point: POINT) -> Option<(RECT, MessageCopy)> {
    if let Some((bounds, prompt)) = copy_target(edit, point) {
        return Some((bounds, MessageCopy::Prompt(prompt)));
    }
    if has_reply_buttons(edit) {
        return document::reply_footer(edit, point).map(|(bounds, reply, branch)| {
            let branch_button = branch_bounds(bounds);
            if branch && inside(branch_button, point) {
                (branch_button, MessageCopy::Branch(reply + 1))
            } else {
                (bounds, MessageCopy::Reply(reply))
            }
        });
    }
    None
}

pub(super) unsafe fn copy_target(edit: H, point: POINT) -> Option<(RECT, usize)> {
    let mut client: RECT = zeroed();
    GetClientRect(edit, &mut client);
    let scroll = scroll_pos(edit).y;
    PROMPT_ROWS.with(|rows| {
        let rows = rows.borrow();
        let rows = rows.as_ref().filter(|rows| rows.edit == edit)?;
        let offset = scroll - rows.scroll_y;
        let (row, button) = rows.bounds.iter().copied().find_map(|mut row| {
            row.top -= offset;
            row.bottom -= offset;
            let right = row.right - document::PROMPT_COPY_INSET;
            let top = row.bottom + document::PROMPT_COPY_GAP;
            let button = RECT {
                left: right - document::PROMPT_COPY_WIDTH,
                right,
                top,
                bottom: top + document::PROMPT_COPY_HEIGHT,
            };
            // Keep the button visible across the gap below its bubble.
            let bridge = RECT {
                top: row.bottom,
                ..button
            };
            (button.bottom <= client.bottom && (inside(row, point) || inside(bridge, point)))
                .then_some((row, button))
        })?;
        let anchor = POINT {
            x: row.left + document::PROMPT_CONTENT_INSET,
            y: ((row.top + row.bottom) / 2).max(client.top),
        };
        let index = document::prompt_at(edit, anchor)?;
        if PROMPT_IMAGES.with(|images| {
            let images = images.borrow();
            images
                .as_ref()
                .filter(|images| images.edit == edit)
                .is_some_and(|images| images.without_copy.contains(&index))
        }) {
            return None;
        }
        Some((button, index))
    })
}

unsafe fn prompt_hover(edit: H, overlay: H, point: Option<POINT>) {
    let next = point.map(|point| (edit, point.x, point.y));
    let old = PROMPT_HOVER.replace(next);
    if old == next {
        return;
    }
    let visual = |hover: Option<(H, i32, i32)>| {
        let (owner, x, y) = hover.filter(|(owner, ..)| *owner == edit)?;
        let point = POINT { x, y };
        let bounds = copy_button(owner, point)?;
        Some((bounds.left, bounds.top, inside(bounds, point)))
    };
    if visual(old) != visual(next) && IsWindowVisible(overlay) != 0 {
        InvalidateRect(overlay, std::ptr::null(), 0);
    }
    if old.is_none() && next.is_some() {
        let mut track = TRACKMOUSEEVENT {
            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: edit,
            dwHoverTime: 0,
        };
        TrackMouseEvent(&mut track);
    }
}

pub unsafe fn install(edit: H) {
    static CLASS: OnceLock<u16> = OnceLock::new();
    let atom = *CLASS.get_or_init(|| {
        let name = wide("CodexLiteTranscriptSurface");
        let mut wc: WNDCLASSW = zeroed();
        wc.hInstance = GetModuleHandleW(std::ptr::null());
        wc.lpszClassName = name.as_ptr();
        wc.lpfnWndProc = Some(surface_proc);
        RegisterClassW(&wc)
    });
    if atom == 0 {
        return;
    }
    let overlay = CreateWindowExW(
        WS_EX_NOACTIVATE,
        atom as usize as *const u16,
        std::ptr::null(),
        WS_CHILD | WS_CLIPSIBLINGS,
        0,
        0,
        1,
        1,
        GetParent(edit),
        0,
        GetModuleHandleW(std::ptr::null()),
        std::ptr::null(),
    );
    if overlay != 0 {
        SetWindowLongPtrW(overlay, GWLP_USERDATA, edit);
        if SetWindowSubclass(edit, Some(edit_proc), SUBCLASS, overlay as usize) == 0 {
            DestroyWindow(overlay);
        }
    }
}
pub struct ReadingPosition {
    character: isize,
    at_end: bool,
}
impl ReadingPosition {
    pub fn bookmark(self) -> Option<isize> {
        (!self.at_end).then_some(self.character)
    }

    pub unsafe fn restore_bookmark(edit: H, character: isize) -> bool {
        if !(0..GetWindowTextLengthW(edit) as isize).contains(&character) {
            return false;
        }
        Self {
            character,
            at_end: false,
        }
        .restore(edit);
        true
    }

    pub unsafe fn save(edit: H) -> Self {
        let mut scroll: SCROLLINFO = zeroed();
        scroll.cbSize = std::mem::size_of::<SCROLLINFO>() as u32;
        scroll.fMask = SIF_RANGE | SIF_PAGE | SIF_POS;
        let at_end = GetScrollInfo(edit, SB_VERT, &mut scroll) != 0
            && scroll.nPage > 0
            && scroll.nPos.saturating_add(scroll.nPage as i32) >= scroll.nMax;
        let first = SendMessageW(edit, EM_GETFIRSTVISIBLELINE, 0, 0);
        let character = SendMessageW(edit, EM_LINEINDEX, first as usize, 0).max(0);
        Self { character, at_end }
    }

    pub unsafe fn restore(self, edit: H) {
        if self.at_end {
            SendMessageW(edit, WM_VSCROLL, SB_BOTTOM as usize, 0);
        } else {
            const EM_EXLINEFROMCHAR: u32 = WM_USER + 54;
            let line = SendMessageW(edit, EM_EXLINEFROMCHAR, 0, self.character);
            let first = SendMessageW(edit, EM_GETFIRSTVISIBLELINE, 0, 0);
            if line >= 0 && line != first {
                SendMessageW(edit, EM_LINESCROLL, 0, line - first);
            }
        }
        let mut position: POINT = zeroed();
        SendMessageW(
            edit,
            document::GET_SCROLL_POS,
            0,
            &mut position as *mut _ as isize,
        );
        if position.x != 0 {
            position.x = 0;
            SendMessageW(
                edit,
                document::SET_SCROLL_POS,
                0,
                &position as *const _ as isize,
            );
        }
    }
}
const PROMPT_WIDTH: &str = "CodexLitePromptWidth";
const CODE_BUTTONS: &str = "CodexLiteCodeButtons";
const REPLY_BUTTONS: &str = "CodexLiteReplyButtons";

pub unsafe fn transcript_buttons(edit: H, code: bool, reply: bool) {
    for (name, enabled) in [(CODE_BUTTONS, code), (REPLY_BUTTONS, reply)] {
        let key = wide(name);
        if enabled {
            SetPropW(edit, key.as_ptr(), 1);
        } else {
            RemovePropW(edit, key.as_ptr());
        }
    }
}

unsafe fn has_reply_buttons(edit: H) -> bool {
    GetPropW(edit, wide(REPLY_BUTTONS).as_ptr()) != 0
}

unsafe fn has_code_buttons(edit: H) -> bool {
    GetPropW(edit, wide(CODE_BUTTONS).as_ptr()) != 0
}

unsafe fn paint_code_buttons(edit: H, dc: HDC, client: RECT) {
    if !has_code_buttons(edit) {
        return;
    }
    let clip = SaveDC(dc);
    IntersectClipRect(dc, client.left, client.top, client.right, client.bottom);
    let dpi = windows_sys::Win32::UI::HiDpi::GetDpiForWindow(edit).max(96) as i32;
    let size = (theme::font_sizes().0 as i32 - 2).max(10) * dpi / 96;
    let font = app_font(theme::general(|s| s.content_face.name()), size, 500);
    if font != 0 {
        SelectObject(dc, font);
    }
    let first = SendMessageW(edit, EM_GETFIRSTVISIBLELINE, 0, 0);
    let bottom = POINT {
        x: client.left,
        y: client.bottom.saturating_sub(1),
    };
    let last_character = SendMessageW(edit, EM_CHARFROMPOS, 0, &bottom as *const POINT as isize);
    let last = SendMessageW(edit, WM_USER + 54, 0, last_character);
    let end = (first.max(last) + 2).min(SendMessageW(edit, EM_GETLINECOUNT, 0, 0));
    for line in first.max(0)..end {
        if line_top(edit, line).is_none_or(|top| top > client.bottom + 4) {
            break;
        }
        let mut buttons = [(zeroed::<RECT>(), false, false); 2];
        let mut count = 0;
        for (target, bounds) in document::inline_targets_with_bounds(edit, line)
            .into_iter()
            .filter(|(target, _)| target.is_code())
            .take(buttons.len())
        {
            if bounds.bottom > client.top
                && bounds.top < client.bottom
                && bounds.right > bounds.left
            {
                buttons[count] = (
                    bounds,
                    target.copy,
                    INLINE_HOVER.get() == Some((edit, target)),
                );
                count += 1;
            }
        }
        appearance::draw_code_toolbar(dc, &buttons[..count], dpi);
    }
    RestoreDC(dc, clip);
    if font != 0 {
        DeleteObject(font);
    }
}

pub unsafe fn set_prompt_width(edit: H, width: Option<i32>) {
    let key = wide(PROMPT_WIDTH);
    if let Some(width) = width {
        SetPropW(edit, key.as_ptr(), width as isize);
    } else {
        RemovePropW(edit, key.as_ptr());
        PROMPT_ROWS.with(|rows| rows.borrow_mut().take());
    }
}
unsafe fn rounds_prompts(edit: H) -> bool {
    prompt_width(edit) > 0
}

unsafe fn prompt_width(edit: H) -> i32 {
    GetPropW(edit, wide(PROMPT_WIDTH).as_ptr()) as i32
}

fn bitmap_color(color: u32) -> u32 {
    (color & 255) << 16 | (color & 0xff00) | (color >> 16)
}
fn round_prompt_pixels(
    pixels: &mut [u32],
    width: usize,
    height: usize,
    edge: usize,
    fill: u32,
    canvas: u32,
) -> Vec<RECT> {
    let mut bounds = Vec::new();
    if fill == canvas || edge == 0 {
        return bounds;
    }
    let end = (edge + 4).min(width);
    let start = edge.saturating_sub(17).min(end);
    let shaded = |pixel: u32| pixel & 0x00ff_ffff == fill;
    let mut top = 0;
    while top < height {
        let has_card = |data: &[u32], y| {
            data[y * width + start..y * width + end]
                .iter()
                .copied()
                .any(shaded)
        };
        if !has_card(pixels, top) {
            top += 1;
            continue;
        }
        let mut bottom = top + 1;
        while bottom < height && has_card(pixels, bottom) {
            bottom += 1;
        }
        let mid = (top + bottom) / 2;
        let row = &pixels[mid * width..(mid + 1) * width];
        if let (Some(left), Some(right)) = (
            row.iter().position(|&pixel| shaded(pixel)),
            row.iter().rposition(|&pixel| shaded(pixel)),
        ) {
            bounds.push(RECT {
                left: left as i32,
                top: top as i32,
                right: (right + 1) as i32,
                bottom: bottom as i32,
            });
            let radius = 12.min((bottom - top) / 2).min((right - left + 1) / 2);
            for offset_y in 0..radius {
                for offset_x in 0..radius {
                    let x_distance = radius as f32 - offset_x as f32 - 0.5;
                    let y_distance = radius as f32 - offset_y as f32 - 0.5;
                    if x_distance * x_distance + y_distance * y_distance > (radius * radius) as f32
                    {
                        for x in [left + offset_x, right - offset_x] {
                            for (y, clipped) in [
                                (top + offset_y, top == 0),
                                (bottom - 1 - offset_y, bottom == height),
                            ] {
                                let pixel = &mut pixels[y * width + x];
                                if !clipped && shaded(*pixel) {
                                    *pixel = canvas;
                                }
                            }
                        }
                    }
                }
            }
        }
        top = bottom;
    }
    bounds
}

pub unsafe fn sync(edit: H) {
    let overlay = SendMessageW(edit, WM_APP + 72, 0, 0);
    if overlay == 0 {
        return;
    }
    if GetWindowLongPtrW(edit, GWL_STYLE) & WS_VISIBLE as isize == 0
        || !(theme::has_background()
            || rounds_prompts(edit)
            || has_reply_buttons(edit)
            || has_transcript_images(edit))
    {
        if GetWindowLongPtrW(overlay, GWL_STYLE) & WS_VISIBLE as isize != 0 {
            ShowWindow(overlay, SW_HIDE);
        }
        return;
    }
    let mut r: RECT = zeroed();
    GetClientRect(edit, &mut r);
    let parent = GetParent(edit);
    MapWindowPoints(edit, parent, &mut r as *mut _ as *mut POINT, 2);
    let quiet = if appearance::sidebar_motion_width(parent).is_some() {
        SWP_NOREDRAW
    } else {
        0
    };
    let mut current: RECT = zeroed();
    GetWindowRect(overlay, &mut current);
    MapWindowPoints(0, parent, (&mut current as *mut RECT).cast(), 2);
    if EqualRect(&current, &r) == 0
        || GetWindowLongPtrW(overlay, GWL_STYLE) & WS_VISIBLE as isize == 0
    {
        SetWindowPos(
            overlay,
            HWND_TOP,
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOCOPYBITS | quiet,
        );
        let jump = GetDlgItem(parent, JUMP_LATEST as i32);
        if GetWindowLongPtrW(jump, GWL_STYLE) & WS_VISIBLE as isize != 0 {
            SetWindowPos(
                jump,
                HWND_TOP,
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
            );
        }
        appearance::raise_sidebar_toggle(parent);
    }
    if quiet == 0 {
        InvalidateRect(overlay, std::ptr::null(), 0);
    }
}
unsafe fn composite(edit: H, target: H, dc: HDC) {
    let mut r: RECT = zeroed();
    GetClientRect(edit, &mut r);
    let (w, h) = (r.right, r.bottom);
    if dc == 0 || w <= 0 || h <= 0 {
        return;
    }
    let rendered_width = prompt_width(edit);
    let rounded = rendered_width > 0;
    let wallpaper = theme::has_background();
    if !rounded && !wallpaper {
        SendMessageW(edit, PRINT_TEXT, dc as usize, 0);
        paint_transcript_overlays(edit, dc, r);
        return;
    }
    let foreground_dc = CreateCompatibleDC(dc);
    let background_dc = if wallpaper { CreateCompatibleDC(dc) } else { 0 };

    let mut raw = std::ptr::null_mut();
    let foreground = if rounded {
        let mut bitmap: BITMAPINFO = zeroed();
        bitmap.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bitmap.bmiHeader.biWidth = w;
        bitmap.bmiHeader.biHeight = -h;
        bitmap.bmiHeader.biPlanes = 1;
        bitmap.bmiHeader.biBitCount = 32;
        CreateDIBSection(dc, &bitmap, DIB_RGB_COLORS, &mut raw, 0, 0)
    } else {
        CreateCompatibleBitmap(dc, w, h)
    };
    let background = if wallpaper {
        CreateCompatibleBitmap(dc, w, h)
    } else {
        0
    };
    if foreground_dc != 0
        && foreground != 0
        && (!wallpaper || (background_dc != 0 && background != 0))
    {
        let previous = SelectObject(foreground_dc, foreground);
        SetDCBrushColor(foreground_dc, theme::color(appearance::CANVAS));
        FillRect(foreground_dc, &r, GetStockObject(DC_BRUSH));
        SendMessageW(edit, PRINT_TEXT, foreground_dc as usize, 0);
        if rounded && !raw.is_null() {
            GdiFlush();
            let mut format: RECT = zeroed();
            SendMessageW(edit, EM_GETRECT, 0, (&mut format as *mut RECT) as isize);
            // The RTF keeps its explicit table width until the document is rebuilt.
            let prompt_edge = (format.left + rendered_width).clamp(0, w) as usize;
            let pixels = std::slice::from_raw_parts_mut(raw.cast::<u32>(), w as usize * h as usize);
            let bounds = round_prompt_pixels(
                pixels,
                w as usize,
                h as usize,
                prompt_edge,
                bitmap_color(theme::color(appearance::COMPOSER)),
                bitmap_color(theme::color(appearance::CANVAS)),
            );
            let scroll_y = scroll_pos(edit).y;
            PROMPT_ROWS.with(|rows| {
                *rows.borrow_mut() = Some(PromptRows {
                    edit,
                    scroll_y,
                    bounds,
                })
            });
        }
        if wallpaper {
            let previous_background = SelectObject(background_dc, background);
            appearance::draw_chat_background(background_dc, target, r);
            TransparentBlt(
                background_dc,
                0,
                0,
                w,
                h,
                foreground_dc,
                0,
                0,
                w,
                h,
                theme::color(appearance::CANVAS),
            );
            paint_transcript_overlays(edit, background_dc, r);
            BitBlt(dc, 0, 0, w, h, background_dc, 0, 0, SRCCOPY);
            SelectObject(background_dc, previous_background);
        } else {
            paint_transcript_overlays(edit, foreground_dc, r);
            BitBlt(dc, 0, 0, w, h, foreground_dc, 0, 0, SRCCOPY);
        }
        SelectObject(foreground_dc, previous);
    } else {
        SendMessageW(edit, PRINT_TEXT, dc as usize, 0);
        paint_transcript_overlays(edit, dc, r);
    }
    for bitmap in [foreground, background] {
        if bitmap != 0 {
            DeleteObject(bitmap);
        }
    }
    for layer in [foreground_dc, background_dc] {
        if layer != 0 {
            DeleteDC(layer);
        }
    }
}

unsafe fn paint_transcript_overlays(edit: H, dc: HDC, r: RECT) {
    paint_code_buttons(edit, dc, r);
    draw_transcript_images(edit, dc, r);
    if let Some((_, x, y)) = PROMPT_HOVER.get().filter(|(window, ..)| *window == edit) {
        let point = POINT { x, y };
        if let Some((button, target)) = message_copy_target(edit, point) {
            match target {
                MessageCopy::Prompt(_) => appearance::draw_prompt_copy(dc, button, inside(button, point)),
                _ => {
                    if let Some((copy, _, branch)) = document::reply_footer(edit, point) {
                        appearance::draw_prompt_copy(dc, copy, inside(copy, point));
                        if branch {
                            let button = branch_bounds(copy);
                            appearance::draw_reply_branch(dc, button, inside(button, point));
                        }
                    }
                }
            }
        }
    }
}

unsafe extern "system" fn surface_proc(h: H, m: u32, w: usize, l: isize) -> isize {
    let edit = GetWindowLongPtrW(h, GWLP_USERDATA);
    match m {
        WM_NCHITTEST => HTTRANSPARENT as isize,
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = zeroed();
            let dc = BeginPaint(h, &mut ps);
            if edit != 0 {
                composite(edit, h, dc);
            }
            EndPaint(h, &ps);
            0
        }
        WM_PRINTCLIENT if edit != 0 => {
            composite(edit, h, w as HDC);
            0
        }
        _ => DefWindowProcW(h, m, w, l),
    }
}
unsafe fn inline_hover(edit: H, overlay: H, next: Option<document::InlineTarget>) {
    let next = next.map(|target| (edit, target));
    let previous = INLINE_HOVER.replace(next);
    if previous == next {
        return;
    }
    if let Some((window, target)) = previous {
        document::color_inline_action(window, target, false);
    }
    if let Some((_, target)) = next {
        document::color_inline_action(edit, target, true);
        if previous.is_none() {
            let mut track = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: edit,
                dwHoverTime: 0,
            };
            TrackMouseEvent(&mut track);
        }
    }
    InvalidateRect(edit, std::ptr::null(), 0);
    if IsWindowVisible(overlay) != 0 {
        InvalidateRect(overlay, std::ptr::null(), 0);
    }
}

unsafe extern "system" fn edit_proc(
    h: H,
    m: u32,
    w: usize,
    l: isize,
    id: usize,
    data: usize,
) -> isize {
    if m == WM_COPY || (m == WM_CHAR && w == 3) {
        if let Some(value) = document::plain_selection(h) {
            chatmenu::copy(h, &value);
        }
        return 0;
    }
    let overlay = data as H;
    if m == WM_APP + 72 {
        return overlay;
    }
    if m == document::EM_SETTEXTEX || m == WM_NCDESTROY {
        document::clear_copy_markers(h);
        INLINE_HOVER.with(|hover| {
            if hover.get().is_some_and(|(window, _)| window == h) {
                hover.set(None);
            }
        });
        PROMPT_ROWS.with(|rows| rows.borrow_mut().take());
    }
    if m == WM_NCDESTROY {
        PICTURE_PRESSED.set(None);
        PROMPT_IMAGES.with(|active| {
            let mut active = active.borrow_mut();
            if active.as_ref().is_some_and(|pictures| pictures.edit == h) {
                active.take();
            }
        });
        stop_motion(h);
        stop_autoscroll(h);
        PROMPT_HOVER.set(None);
        COPY_PRESSED.set(None);
        if MARGIN_PRESSED.get() == h {
            MARGIN_PRESSED.set(0);
        }
        RemoveWindowSubclass(h, Some(edit_proc), id);
        if IsWindow(overlay) != 0 {
            DestroyWindow(overlay);
        }
        return DefSubclassProc(h, m, w, l);
    }
    if m == WM_MOUSELEAVE || (m == WM_SHOWWINDOW && w == 0) {
        prompt_hover(h, overlay, None);
    }
    if matches!(
        m,
        WM_CAPTURECHANGED | WM_CANCELMODE | document::EM_SETTEXTEX
    ) && COPY_PRESSED.get().is_some_and(|(edit, _)| edit == h)
    {
        COPY_PRESSED.set(None);
        if m != WM_CAPTURECHANGED && GetCapture() == h {
            ReleaseCapture();
        }
    }
    if matches!(m, WM_CAPTURECHANGED | WM_CANCELMODE) && MARGIN_PRESSED.get() == h {
        MARGIN_PRESSED.set(0);
        if m == WM_CANCELMODE && GetCapture() == h {
            ReleaseCapture();
        }
    }
    if matches!(m, WM_CAPTURECHANGED | WM_CANCELMODE)
        && PICTURE_PRESSED.get().is_some_and(|(edit, _)| edit == h)
    {
        PICTURE_PRESSED.set(None);
        if m == WM_CANCELMODE && GetCapture() == h {
            ReleaseCapture();
        }
    }
    if m == WM_LBUTTONUP && MARGIN_PRESSED.get() == h {
        MARGIN_PRESSED.set(0);
        if GetCapture() == h {
            ReleaseCapture();
        }
        return 0;
    }
    if m == WM_MOUSEMOVE && MARGIN_PRESSED.get() == h && w & LEFT_BUTTON != 0 {
        return 0;
    }
    if matches!(m, WM_LBUTTONDOWN | WM_LBUTTONUP) {
        let point = POINT {
            x: l as i16 as i32,
            y: (l >> 16) as i16 as i32,
        };
        if m == WM_LBUTTONDOWN {
            if let Some(action) = picture_action_at(h, point) {
                SetCapture(h);
                PICTURE_PRESSED.set(Some((h, action)));
                return 0;
            }
        } else if let Some((_, action)) = PICTURE_PRESSED.get().filter(|(edit, _)| *edit == h) {
            PICTURE_PRESSED.set(None);
            if GetCapture() == h {
                ReleaseCapture();
            }
            if picture_action_at(h, point) == Some(action) {
                SendMessageW(GetParent(h), INLINE_ACTION_AT, action, h);
            }
            return 0;
        }
        let hit = message_copy_target(h, point)
            .filter(|(button, _)| inside(*button, point))
            .map(|(_, index)| index);
        if m == WM_LBUTTONDOWN && PROMPT_HOVER.get().is_some_and(|(edit, ..)| edit == h) {
            if let Some(index) = hit {
                COPY_PRESSED.set(Some((h, index)));
                SetCapture(h);
                return 0;
            }
        }
        if m == WM_LBUTTONUP {
            if let Some((_, index)) = COPY_PRESSED.get().filter(|(edit, _)| *edit == h) {
                COPY_PRESSED.set(None);
                ReleaseCapture();
                if hit == Some(index) {
                    let (command, index) = match index {
                        MessageCopy::Prompt(index) => (COPY_PROMPT_AT, index),
                        MessageCopy::Reply(index) => (INLINE_ACTION_AT, index),
                        MessageCopy::Branch(index) => (INLINE_ACTION_AT, index),
                    };
                    SendMessageW(GetParent(h), command, index, h);
                }
                return 0;
            }
        }
    }
    if matches!(m, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK) {
        let point = POINT {
            x: l as i16 as i32,
            y: (l >> 16) as i16 as i32,
        };
        if blank_margin(h, point) {
            // Rich Edit treats its selection margin as a shortcut for selecting text.
            stop_motion(h);
            let mut caret = 0u32;
            SendMessageW(h, EM_GETSEL, 0, &mut caret as *mut _ as isize);
            SetFocus(h);
            SendMessageW(h, EM_SETSEL, caret as usize, caret as isize);
            SetCapture(h);
            if GetCapture() == h {
                MARGIN_PRESSED.set(h);
            }
            return 0;
        }
    }
    if m == WM_TIMER && w == AUTO_SCROLL_TIMER {
        tick_autoscroll(h);
        return 0;
    }
    if let Some(mut auto) = AUTO_SCROLL.get().filter(|auto| auto.window == h) {
        match m {
            WM_MBUTTONUP | WM_CANCELMODE | WM_CAPTURECHANGED => {
                stop_autoscroll(h);
                if m == WM_MBUTTONUP {
                    return 0;
                }
            }
            WM_SHOWWINDOW if w == 0 => stop_autoscroll(h),
            WM_SETCURSOR => {
                SetCursor(LoadCursorW(0, IDC_SIZENS));
                return 1;
            }
            WM_MOUSEMOVE => {
                let mut point = POINT {
                    x: l as i16 as i32,
                    y: (l >> 16) as i16 as i32,
                };
                if ClientToScreen(h, &mut point) != 0 {
                    auto.pointer = point.y;
                    AUTO_SCROLL.set(Some(auto));
                }
                return 0;
            }
            _ => {}
        }
    }
    if m == WM_SETCURSOR && (l as u16) as u32 == HTCLIENT {
        let mut point: POINT = zeroed();
        let cursor = if GetCursorPos(&mut point) != 0 && ScreenToClient(h, &mut point) != 0 {
            text_cursor_at(
                h,
                point,
                document::inline_action_at(h, Some(point)).is_some()
                    || picture_action_at(h, point).is_some(),
            )
        } else {
            IDC_IBEAM
        };
        SetCursor(LoadCursorW(0, cursor));
        return 1;
    }
    if matches!(m, WM_MOUSELEAVE | WM_MOUSEWHEEL | WM_VSCROLL | WM_KILLFOCUS)
        && INLINE_HOVER.get().is_some()
    {
        inline_hover(h, overlay, None);
    }
    if m == WM_TIMER && w == SCROLL_TIMER {
        animate_scroll(h);
        return 0;
    }
    if m == WM_MOUSEWHEEL && start_motion(h, w) {
        return 0;
    }
    if matches!(
        m,
        WM_SIZE | WM_VSCROLL | WM_KEYDOWN | WM_LBUTTONDOWN | WM_NCLBUTTONDOWN | WM_SETREDRAW
    ) || (m == document::SET_SCROLL_POS && !APPLYING_FRAME.get())
        || (m == WM_SHOWWINDOW && w == 0)
    {
        stop_motion(h);
    }
    if m == PRINT_TEXT {
        return DefSubclassProc(h, WM_PRINTCLIENT, w, PRF_CLIENT as isize);
    }
    if m == WM_PRINTCLIENT
        && (theme::has_background()
            || rounds_prompts(h)
            || has_code_buttons(h)
            || has_reply_buttons(h)
            || has_transcript_images(h))
    {
        composite(h, h, w as HDC);
        return 0;
    }
    if m == WM_PAINT
        && (rounds_prompts(h)
            || has_code_buttons(h)
            || has_reply_buttons(h)
            || has_transcript_images(h))
    {
        // Keep exposed pixels consistent when a Settings pane or a resize
        // briefly uncovers the Rich Edit behind the transcript overlay.
        let mut paint: PAINTSTRUCT = zeroed();
        let dc = BeginPaint(h, &mut paint);
        let overlay_visible = IsWindowVisible(overlay) != 0;
        let mut clip: RECT = zeroed();
        let exposed = dc != 0 && GetClipBox(dc, &mut clip) > NULLREGION as i32;
        if exposed {
            composite(h, h, dc);
        }
        EndPaint(h, &paint);
        if exposed && overlay_visible {
            InvalidateRect(overlay, std::ptr::null(), 0);
        }
        return 0;
    }
    if m == WM_KEYDOWN && w == VK_RETURN as usize && l & (1 << 30) == 0 {
        if let Some(action) = document::inline_action_at(h, None) {
            PostMessageW(GetParent(h), INLINE_ACTION_AT, action.action, h);
            return 0;
        }
    }
    let res = DefSubclassProc(h, m, w, l);
    if m == WM_LBUTTONUP || (m == WM_MOUSEMOVE && w & LEFT_BUTTON == 0) {
        let point = POINT {
            x: l as i16 as i32,
            y: (l >> 16) as i16 as i32,
        };
        let work = document::inline_action_at(h, Some(point));
        if m == WM_LBUTTONUP {
            if let Some(target) = work {
                PostMessageW(GetParent(h), INLINE_ACTION_AT, target.action, h);
            }
        } else {
            if rounds_prompts(h) || has_reply_buttons(h) {
                prompt_hover(h, overlay, Some(point));
            }
            inline_hover(h, overlay, work);
            SetCursor(LoadCursorW(0, text_cursor_at(h, point, work.is_some())));
        }
    }
    let up = match m {
        WM_VSCROLL => matches!(w & 65535, 0 | 2 | 4 | 5 | 6),
        WM_MOUSEWHEEL => (w as i32 >> 16) > 0,
        WM_KEYDOWN => matches!(w, 33 | 36 | 38),
        _ => false,
    };
    if matches!(
        m,
        WM_MOUSEWHEEL | WM_VSCROLL | WM_KEYDOWN | EM_LINESCROLL | document::SET_SCROLL_POS
    ) && !APPLYING_FRAME.get()
    {
        PostMessageW(GetParent(h), OUTPUT_SCROLLED, 0, 0);
    }
    if up && SendMessageW(h, EM_GETFIRSTVISIBLELINE, 0, 0) < 2 {
        PostMessageW(GetParent(h), HISTORY_UP, 0, 0);
    }

    if matches!(m, WM_SIZE | WM_WINDOWPOSCHANGED | WM_SHOWWINDOW) {
        sync(h);
    }
    if matches!(
        m,
        WM_MOUSEWHEEL
            | WM_VSCROLL
            | WM_HSCROLL
            | WM_KEYDOWN
            | WM_LBUTTONDOWN
            | WM_LBUTTONUP
            | WM_LBUTTONDBLCLK
            | WM_SETFOCUS
            | WM_KILLFOCUS
            | EM_LINESCROLL
            | EM_SCROLLCARET
            | EM_SETSEL
            | document::SET_SCROLL_POS
            | WM_TIMER
            | WM_PAINT
    ) || (m == WM_MOUSEMOVE && w & 1 != 0)
    {
        if IsWindowVisible(overlay) != 0 {
            InvalidateRect(overlay, std::ptr::null(), 0);
        }
    }
    res
}
