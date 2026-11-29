//! Native Rich Edit formatting; the transcript stays selectable and accessible.
use super::*;
use crate::file_links::FileLinks;
use pulldown_cmark::{Alignment, CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use std::borrow::Cow;
use std::fmt::Write;

pub fn normalize_prompt(body: &str) -> Cow<'_, str> {
    const SPACES: [&str; 3] = ["&#x20;", "&#X20;", "&#32;"];
    if !SPACES.iter().any(|space| body.contains(space)) {
        return Cow::Borrowed(body);
    }
    let mut clean = String::with_capacity(body.len());
    let mut fence = None;
    for line in body.split_inclusive('\n') {
        let text = line.trim_end_matches(['\r', '\n']);
        let marker = text
            .trim_start()
            .get(..3)
            .filter(|marker| matches!(*marker, "\x60\x60\x60" | "~~~"));
        if let Some(marker) = marker {
            if fence == Some(marker) {
                fence = None;
            } else if fence.is_none() {
                fence = Some(marker);
            }
            clean.push_str(line);
            continue;
        }
        if fence.is_some() || text.starts_with("    ") || text.starts_with('\t') {
            clean.push_str(line);
            continue;
        }
        let mut prose = text.trim_end_matches([' ', '\t']);
        let suffix = &text[prose.len()..];
        let mut spaces = 0;
        while let Some(rest) = SPACES.iter().find_map(|space| prose.strip_suffix(space)) {
            spaces += 1;
            prose = rest;
        }
        clean.push_str(prose);
        clean.extend(std::iter::repeat_n(' ', spaces));
        clean.push_str(suffix);
        clean.push_str(&line[text.len()..]);
    }
    Cow::Owned(clean)
}

#[cfg(test)]
#[test]
fn trailing_encoded_prompt_spaces_render_as_spaces_without_touching_code() {
    let input =
        "looks glitched.&#x20;\r\n\nMention \x60&#x20;\x60 exactly.\n~~~html\ncode&#x20;\n~~~\n";
    let expected =
        "looks glitched. \r\n\nMention \x60&#x20;\x60 exactly.\n~~~html\ncode&#x20;\n~~~\n";
    assert_eq!(normalize_prompt(input), expected);
}
pub const EM_SETTEXTEX: u32 = WM_USER + 97;
const EM_SETEDITSTYLE: u32 = WM_USER + 204;
pub const SES_HIDEGRIDLINES: usize = 0x20000;
const SES_NOFOCUSLINKNOTIFY: usize = 0x20;

pub unsafe fn hide_table_gridlines(edit: H) {
    SendMessageW(
        edit,
        EM_SETEDITSTYLE,
        SES_HIDEGRIDLINES | SES_NOFOCUSLINKNOTIFY,
        (SES_HIDEGRIDLINES | SES_NOFOCUSLINKNOTIFY) as isize,
    );
}
pub const GET_SCROLL_POS: u32 = WM_USER + 221;
pub const SET_SCROLL_POS: u32 = WM_USER + 222;
pub const ENM_LINK: isize = 0x0400_0000;
pub const EN_LINK: u32 = 0x070b;

pub unsafe fn plain_selection(edit: H) -> Option<String> {
    use windows::Win32::UI::Controls::RichEdit::{
        EM_EXGETSEL, EM_GETTEXTEX, GETTEXTEX, GETTEXTEX_FLAGS, GT_NOHIDDENTEXT, GT_SELECTION,
        GT_USECRLF,
    };
    let mut range = [0i32; 2];
    SendMessageW(edit, EM_EXGETSEL, 0, range.as_mut_ptr() as isize);
    let length = usize::try_from(range[1].checked_sub(range[0])?).ok()?;
    if length == 0 {
        return None;
    }
    let mut buffer = vec![0u16; length.checked_mul(2)?.checked_add(1)?];
    let request = GETTEXTEX {
        cb: u32::try_from(buffer.len().checked_mul(2)?).ok()?,
        flags: GETTEXTEX_FLAGS(GT_SELECTION.0 | GT_NOHIDDENTEXT.0 | GT_USECRLF.0),
        codepage: 1200,
        ..Default::default()
    };
    let len = SendMessageW(
        edit,
        EM_GETTEXTEX,
        &request as *const _ as usize,
        buffer.as_mut_ptr() as isize,
    );
    let value = buffer.get(..usize::try_from(len).ok()?)?;
    (!value.is_empty()).then(|| String::from_utf16_lossy(value))
}

const WORK_MARKER: u16 = 0xe010;
const WORK_END: u16 = 0xe011;
const PROMPT_MARKER: u16 = 0xe012;
const PROMPT_END: u16 = 0xe013;
const IMAGE_MARKER: u16 = 0xe014;
const IMAGE_END: u16 = 0xe015;
const CODE_COPY_MARKER: u16 = 0xe016;
const CODE_SAVE_MARKER: u16 = 0xe017;
const REPLY_START: u16 = 0xe018;
const SEARCH_START: u16 = 0xe01b;
const SEARCH_END: u16 = 0xe01c;
const REPLY_COPY: u16 = 0xe019;
const REPLY_END: u16 = 0xe01a;
const REPLY_COPY_AND_BRANCH: u16 = 0xe01d;
const CODE_ACTION_SPACES: usize = 5;
#[derive(Clone)]
pub enum Action {
    ToggleWork(String),
    CopyCode(String),
    CopyReply(String),
    BranchReply(String),
    SaveCode { code: String, language: String },
    OpenLink(String),
    OpenPath(std::path::PathBuf),
    OpenQuestion(String),
    SelectImage(String, usize),
    ViewImage(String),
}
pub struct Rendered {
    pub rtf: String,
    pub actions: Vec<Action>,
    pub prompt_width: Option<i32>,
    pub picture_rows: Vec<Vec<images::Picture>>,
    pub prompts_without_copy: Vec<usize>,
}
#[repr(C, packed(4))]
pub struct LinkNotification {
    pub header: NMHDR,
    message: u32,
    key: usize,
    coords: isize,
    first: i32,
    last: i32,
}
#[repr(C)]
struct TextRange {
    first: i32,
    last: i32,
    buffer: *mut u16,
}

#[derive(Default)]
struct CopyMarkers {
    prompts: Vec<(usize, usize)>,
    replies: Vec<ReplyCopy>,
}

struct ReplyCopy {
    start: usize,
    footer: usize,
    action: usize,
    branch: bool,
}

thread_local! {
    static COPY_MARKERS: RefCell<HashMap<H, CopyMarkers>> = RefCell::new(HashMap::new());
}

pub(super) fn clear_copy_markers(edit: H) {
    COPY_MARKERS.with(|markers| markers.borrow_mut().remove(&edit));
}

unsafe fn index_copy_markers(edit: H) {
    use windows::Win32::UI::Controls::RichEdit::{
        EM_GETTEXTEX, EM_GETTEXTLENGTHEX, GETTEXTEX, GETTEXTLENGTHEX, GTL_NUMCHARS, GTL_PRECISE,
        GT_RAWTEXT,
    };
    let query = GETTEXTLENGTHEX {
        flags: GTL_NUMCHARS | GTL_PRECISE,
        codepage: 1200,
    };
    let length = SendMessageW(edit, EM_GETTEXTLENGTHEX, &query as *const _ as usize, 0);
    if length <= 0 || length >= (u32::MAX / 2) as isize {
        return;
    }
    let mut raw = vec![0u16; length as usize + 1];
    let query = GETTEXTEX {
        cb: (raw.len() * 2) as u32,
        flags: GT_RAWTEXT,
        codepage: 1200,
        ..Default::default()
    };
    let actual = SendMessageW(
        edit,
        EM_GETTEXTEX,
        &query as *const _ as usize,
        raw.as_mut_ptr() as isize,
    );
    let mut markers = CopyMarkers::default();
    let mut start = None;
    let read_index = |at: usize, end: u16| {
        let tail = &raw[at + 1..];
        let end = tail.iter().take(23).position(|unit| *unit == end)?;
        String::from_utf16(&tail[..end]).ok()?.parse::<usize>().ok()
    };
    for (at, &unit) in raw.iter().take(actual.max(0) as usize).enumerate() {
        match unit {
            PROMPT_MARKER => {
                if let Some(index) = read_index(at, PROMPT_END) {
                    markers.prompts.push((at, index));
                }
            }
            REPLY_START => start = Some(at),
            REPLY_COPY | REPLY_COPY_AND_BRANCH => {
                if let (Some(start), Some(action)) = (start.take(), read_index(at, REPLY_END)) {
                    markers.replies.push(ReplyCopy {
                        start,
                        // Rich Edit can position a hidden marker on the preceding
                        // table row. The visible space anchors the footer's own line.
                        footer: at.saturating_sub(1),
                        action,
                        branch: unit == REPLY_COPY_AND_BRANCH,
                    });
                }
            }
            _ => {}
        }
    }
    COPY_MARKERS.with(|cache| cache.borrow_mut().insert(edit, markers));
}

#[cfg(test)]
pub(super) unsafe fn reply_copy_target(edit: H, point: POINT) -> Option<(RECT, usize)> {
    reply_footer(edit, point).map(|(bounds, action, _)| (bounds, action))
}

pub(super) unsafe fn reply_footer(edit: H, point: POINT) -> Option<(RECT, usize, bool)> {
    let mut column: RECT = zeroed();
    SendMessageW(edit, EM_GETRECT, 0, &mut column as *mut _ as isize);
    if point.x < column.left || point.x >= column.right {
        return None;
    }
    let character = usize::try_from(SendMessageW(
        edit,
        EM_CHARFROMPOS,
        0,
        &point as *const _ as isize,
    ))
    .ok()?;
    let mut client: RECT = zeroed();
    GetClientRect(edit, &mut client);
    let position_y = |index: usize| {
        let mut position: POINT = zeroed();
        SendMessageW(
            edit,
            EM_POSFROMCHAR,
            &mut position as *mut _ as usize,
            index as isize,
        );
        position.y
    };
    let bounds = |footer| {
        let top = position_y(footer) + PROMPT_COPY_GAP;
        RECT {
            left: column.left,
            right: column.left + PROMPT_COPY_WIDTH,
            top,
            bottom: top + PROMPT_COPY_HEIGHT,
        }
    };
    COPY_MARKERS.with(|markers| {
        let markers = markers.borrow();
        let replies = &markers.get(&edit)?.replies;
        let next = replies.partition_point(|reply| reply.footer < character);
        // A hit within the footer may land just beyond its hidden marker.
        for index in [next, next.wrapping_sub(1)] {
            let Some(reply) = replies.get(index) else {
                continue;
            };
            let rect = bounds(reply.footer);
            if rect.top < client.top || rect.bottom > client.bottom {
                continue;
            }
            let right = rect.right + if reply.branch { PROMPT_COPY_WIDTH + 4 } else { 0 };
            let over_button = point.x < right
                && (rect.top - PROMPT_COPY_GAP..rect.bottom).contains(&point.y);
            let over_reply = (reply.start..=reply.footer).contains(&character)
                && (position_y(reply.start)..rect.bottom).contains(&point.y);
            if over_button || over_reply {
                return Some((rect, reply.action, reply.branch));
            }
        }
        None
    })
}

pub unsafe fn prompt_at(edit: H, point: POINT) -> Option<usize> {
    let character = usize::try_from(SendMessageW(
        edit,
        EM_CHARFROMPOS,
        0,
        &point as *const _ as isize,
    ))
    .ok()?;
    COPY_MARKERS.with(|cache| {
        let cache = cache.borrow();
        let prompts = &cache.get(&edit)?.prompts;
        let previous = prompts
            .partition_point(|&(position, _)| position <= character)
            .checked_sub(1)?;
        Some(prompts[previous].1)
    })
}

pub unsafe fn clicked_action(edit: H, link: &LinkNotification) -> Option<(usize, Option<POINT>)> {
    if link.header.hwndFrom != edit
        || !matches!(link.message, WM_LBUTTONUP | WM_RBUTTONUP | WM_KEYDOWN)
        || (link.message == WM_KEYDOWN && link.key != VK_RETURN as usize)
        || link.first < 0
        || link.last <= link.first
    {
        return None;
    }
    // The action ID is in the Rich Edit field prefix, even when its visible URL spans many lines.
    let last = link.last.min(link.first.saturating_add(128));
    let mut buffer = [0u16; 129];
    let range = TextRange {
        first: link.first,
        last,
        buffer: buffer.as_mut_ptr(),
    };
    SendMessageW(edit, WM_USER + 75, 0, (&range as *const TextRange) as isize);
    let caption = String::from_utf16_lossy(&buffer);
    let index = caption
        .split_once("lite://action/")?
        .1
        .split(['"', '\0'])
        .next()?
        .parse()
        .ok()?;
    let point = if link.message == WM_RBUTTONUP {
        let coords = link.coords;
        let mut point = POINT {
            x: coords as i16 as i32,
            y: (coords >> 16) as i16 as i32,
        };
        if ClientToScreen(edit, &mut point) == 0 {
            return None;
        }
        Some(point)
    } else {
        None
    };
    Some((index, point))
}
// Hidden tags identify inline controls without Rich Edit's link underline.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct InlineTarget {
    pub action: usize,
    first: i32,
    last: i32,
    code: bool,
    pub copy: bool,
}

pub unsafe fn inline_action_at(edit: H, point: Option<POINT>) -> Option<InlineTarget> {
    let mut selection = [0i32; 2];
    SendMessageW(edit, WM_USER + 52, 0, selection.as_mut_ptr() as isize); // EM_EXGETSEL
    if selection[0] != selection[1] {
        return None;
    }
    let character = match point {
        Some(ref p) => SendMessageW(edit, EM_CHARFROMPOS, 0, p as *const POINT as isize),
        None => selection[0] as isize,
    };
    let line = SendMessageW(edit, WM_USER + 54, 0, character); // EM_EXLINEFROMCHAR
    if let Some(point) = point {
        return inline_targets_with_bounds(edit, line)
            .into_iter()
            .find_map(|(target, bounds)| {
                (point.x >= bounds.left
                    && point.x < bounds.right
                    && point.y >= bounds.top
                    && point.y < bounds.bottom)
                    .then_some(target)
            });
    }
    inline_targets_on_line(edit, line)
        .into_iter()
        .find(|target| (target.first as isize..target.last as isize).contains(&character))
}

pub unsafe fn inline_targets_with_bounds(edit: H, line: isize) -> Vec<(InlineTarget, RECT)> {
    let mut targets: Vec<_> = inline_targets_on_line(edit, line)
        .into_iter()
        .map(|target| (target, target.bounds(edit)))
        .collect();
    if let [(copy, left), (save, right)] = targets.as_mut_slice() {
        if copy.is_code() && copy.copy && save.is_code() && !save.copy && left.top == right.top {
            let center = left.left + (right.right - left.left) / 2;
            left.right = center;
            right.left = center;
        }
    }
    targets
}

pub unsafe fn inline_targets_on_line(edit: H, line: isize) -> Vec<InlineTarget> {
    let mut targets = Vec::new();
    let first = SendMessageW(edit, EM_LINEINDEX, line as usize, 0);
    let count = SendMessageW(edit, EM_LINELENGTH, first as usize, 0);
    if first < 0 || !(3..=160).contains(&count) {
        return targets;
    }
    let mut buffer = [0u16; 161];
    let range = TextRange {
        first: first as i32,
        last: (first + count) as i32,
        buffer: buffer.as_mut_ptr(),
    };
    let length = SendMessageW(edit, WM_USER + 75, 0, &range as *const TextRange as isize);
    let Some(units) = buffer.get(..length as usize) else {
        return targets;
    };
    for (start, &marker) in units.iter().enumerate() {
        let code = matches!(marker, CODE_COPY_MARKER | CODE_SAVE_MARKER);
        if !code && !(start == 0 && marker == WORK_MARKER) {
            continue;
        }
        let tail = &units[start + 1..];
        let Some(end) = tail.iter().position(|&ch| ch == WORK_END) else {
            continue;
        };
        let mut label = &tail[end + 1..];
        if code {
            label = label.get(..CODE_ACTION_SPACES).unwrap_or_default();
            if label.len() != CODE_ACTION_SPACES
                || !label.iter().all(|unit| matches!(unit, 32 | 160))
            {
                continue;
            }
        }
        let visible_first = first + (start + end + 2) as isize;
        let visible_last = visible_first + label.len() as isize;
        if let Ok(action) = String::from_utf16_lossy(&tail[..end]).parse() {
            targets.push(InlineTarget {
                action,
                first: visible_first as i32,
                last: visible_last as i32,
                code,
                copy: marker == CODE_COPY_MARKER,
            });
        }
    }
    targets
}

impl InlineTarget {
    pub fn is_code(self) -> bool {
        self.code
    }

    pub unsafe fn bounds(self, edit: H) -> RECT {
        let mut left: POINT = zeroed();
        let mut right: POINT = zeroed();
        SendMessageW(
            edit,
            EM_POSFROMCHAR,
            &mut left as *mut POINT as usize,
            self.first as isize,
        );
        SendMessageW(
            edit,
            EM_POSFROMCHAR,
            &mut right as *mut POINT as usize,
            self.last as isize,
        );
        let dpi = windows_sys::Win32::UI::HiDpi::GetDpiForWindow(edit).max(96) as i32;
        let leading = if self.code { 22 * dpi / 96 } else { 0 };
        let trailing = if self.code { 9 * dpi / 96 } else { 0 };
        let label_right = if self.code {
            // Rich Edit may report the position of the last glyph rather than its end.
            right
                .x
                .max(left.x + (theme::font_sizes().0 as i32 * 3 * dpi / 96))
        } else {
            right.x
        };
        let height = (theme::font_sizes().0 as i32 + if self.code { 7 } else { 6 }) * dpi / 96;
        let top = left.y + if self.code { 9 * dpi / 96 } else { 0 };
        RECT {
            left: left.x - leading,
            top,
            right: label_right + trailing,
            bottom: top + height,
        }
    }
}

unsafe fn text_document(edit: H) -> Option<windows::Win32::UI::Controls::RichEdit::ITextDocument> {
    use windows::{
        core::{IUnknown, Interface},
        Win32::UI::Controls::RichEdit::{ITextDocument, EM_GETOLEINTERFACE},
    };
    let mut raw: *mut std::ffi::c_void = std::ptr::null_mut();
    if SendMessageW(edit, EM_GETOLEINTERFACE, 0, &mut raw as *mut _ as isize) == 0 || raw.is_null()
    {
        return None;
    }
    IUnknown::from_raw(raw).cast::<ITextDocument>().ok()
}

fn blue_foreground(color: i32) -> bool {
    if color == link_color() as i32 {
        return true;
    }
    if !(0..=0x00ff_ffff).contains(&color) {
        return false;
    }
    let (red, green, blue) = (color & 255, (color >> 8) & 255, color >> 16);
    let chroma = blue - red.min(green);
    // Cover blue from cyan-blue through blue-violet. Keep neutral text with a
    // slight cool tint on the I-beam cursor.
    chroma >= 10
        && chroma * 7 >= blue
        && (blue - green) * 6 >= chroma
        && (red - green) * 3 <= chroma
}

pub(super) unsafe fn blue_text_at(edit: H, point: POINT) -> bool {
    use windows::Win32::UI::Controls::RichEdit::{
        tomAllowOffClient, tomClientCoord, tomConstants, tomEnd, tomStart,
    };
    let character = SendMessageW(edit, EM_CHARFROMPOS, 0, &point as *const _ as isize) as i32;
    if character < 0 {
        return false;
    }
    let Some(document) = text_document(edit) else {
        return false;
    };
    let flags = tomClientCoord.0 | tomAllowOffClient.0;
    // Rich Edit reports the nearest caret boundary, so check the character
    // on either side using the text range's actual bounds.
    for index in [character, character - 1]
        .into_iter()
        .filter(|&index| index >= 0)
    {
        let Ok(range) = document.Range(index, index + 1) else {
            continue;
        };
        if !range
            .GetFont()
            .and_then(|font| font.GetForeColor())
            .is_ok_and(blue_foreground)
        {
            continue;
        }
        let mut start: POINT = zeroed();
        let mut end: POINT = zeroed();
        if range
            .GetPoint(tomConstants(flags | tomStart.0 | TA_TOP as i32), &mut start.x, &mut start.y)
            .is_ok()
            && range
                .GetPoint(tomConstants(flags | tomEnd.0 | TA_BOTTOM as i32), &mut end.x, &mut end.y)
                .is_ok()
            && (start.x.min(end.x)..start.x.max(end.x)).contains(&point.x)
            && (start.y..end.y).contains(&point.y)
        {
            return true;
        }
    }
    false
}

pub unsafe fn color_inline_action(edit: H, work: InlineTarget, hover: bool) -> bool {
    if work.is_code() {
        return true;
    }
    let Some(document) = text_document(edit) else {
        return false;
    };
    let font = document
        .Range(work.first, work.last)
        .and_then(|range| range.GetFont());
    let color = if hover {
        theme::color(223 | (242 << 8) | (248 << 16))
    } else {
        work_color()
    };
    // TOM respects the edit's read-only state, including format changes.
    let readonly = GetWindowLongPtrW(edit, GWL_STYLE) & ES_READONLY as isize != 0;
    if readonly {
        SendMessageW(edit, EM_SETREADONLY, 0, 0);
    }
    let changed = font
        .and_then(|font| font.SetForeColor(color as i32))
        .is_ok();
    if readonly {
        SendMessageW(edit, EM_SETREADONLY, 1, 0);
    }
    changed
}

fn start_link(out: &mut String, actions: &mut Vec<Action>, action: Action) {
    let index = actions.len();
    let style = match &action {
        Action::OpenLink(_) | Action::OpenPath(_) | Action::OpenQuestion(_) => r"\cf11\ul ",
        _ => "",
    };
    actions.push(action);
    let _ = write!(
        out,
        r#"{{\field{{\*\fldinst HYPERLINK "lite://action/{index}"}}{{\fldrslt "#
    );
    out.push_str(style);
}
fn link(out: &mut String, actions: &mut Vec<Action>, caption: &str, action: Action) {
    start_link(out, actions, action);
    rich_text(out, caption);
    out.push_str("}}");
}
pub fn web_url(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    (scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http"))
        && rest
            .split(['/', '?', '#'])
            .next()
            .is_some_and(|host| !host.is_empty())
        && !url
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '\\' | '"' | '<' | '>'))
}
#[repr(C)]
struct SetText {
    flags: u32,
    codepage: u32,
}
fn rich_text(out: &mut String, s: &str) {
    for c in s.encode_utf16() {
        match c {
            13 => {}
            10 => out.push_str("\\line "),
            9 => out.push_str("\\tab "),
            92 | 123 | 125 => {
                out.push('\\');
                out.push(c as u8 as char);
            }
            32..=126 => out.push(c as u8 as char),
            _ => {
                let _ = write!(out, "\\u{}?", c as i16);
            }
        }
    }
}
fn header() -> String {
    let face = theme::general(|settings| settings.content_face.name());
    let mut out = format!(
        r"{{\rtf1\ansi\deff0\uc1{{\fonttbl{{\f0 {face};}}{{\f1 {face};}}{{\f2 {face};}}{{\f3\fmodern Consolas;}}}}{{\colortbl;",
    );
    for (r, g, b) in [
        (223, 242, 248),
        (108, 232, 217),
        (182, 189, 255),
        (148, 244, 190),
        (255, 178, 182),
        (167, 195, 212),
        (17, 60, 57),
        (68, 36, 53),
        (17, 52, 71),
    ] {
        let c = theme::color(r | (g << 8) | (b << 16));
        let _ = write!(
            out,
            r"\red{}\green{}\blue{};",
            c & 255,
            (c >> 8) & 255,
            (c >> 16) & 255
        );
    }
    let bubble = theme::color(appearance::COMPOSER);
    let _ = write!(
        out,
        r"\red{}\green{}\blue{};",
        bubble & 255,
        (bubble >> 8) & 255,
        (bubble >> 16) & 255
    );
    let color = link_color();
    let (red, green, blue) = (color & 255, (color >> 8) & 255, (color >> 16) & 255);
    let _ = write!(out, r"\red{red}\green{green}\blue{blue};");
    let shade = work_color();
    let _ = write!(
        out,
        r"\red{}\green{}\blue{};",
        shade & 255,
        (shade >> 8) & 255,
        (shade >> 16) & 255
    );
    let divider = if theme::is_light() {
        0x00d0d0d0
    } else {
        0x00524a44
    };
    let _ = write!(
        out,
        r"\red{}\green{}\blue{};",
        divider & 255,
        (divider >> 8) & 255,
        (divider >> 16) & 255
    );
    let code_header = appearance::highlight_color(appearance::COMPOSER, 3);
    let color = if code_header == bubble {
        code_header ^ 1
    } else {
        code_header
    };
    let _ = write!(
        out,
        r"\red{}\green{}\blue{};",
        color & 255,
        (color >> 8) & 255,
        (color >> 16) & 255,
    );
    let code_surface = appearance::highlight_color(appearance::COMPOSER, 1);
    // The transcript compositor finds user bubbles by their fill color.
    let code_surface = if code_surface == bubble {
        code_surface ^ 1
    } else {
        code_surface
    };
    let _ = write!(
        out,
        r"\red{}\green{}\blue{};",
        code_surface & 255,
        (code_surface >> 8) & 255,
        (code_surface >> 16) & 255,
    );
    out.push('}');
    out
}

fn link_color() -> u32 {
    if theme::is_light() {
        0x00bc5800
    } else {
        0x00ffa55b
    }
}

fn work_color() -> u32 {
    let muted = theme::color(167 | (195 << 8) | (212 << 16));
    let target = if theme::is_light() {
        0
    } else {
        theme::color(appearance::CANVAS)
    };
    [0, 8, 16].into_iter().fold(0, |color, shift| {
        let value = (((muted >> shift) & 255) * 75 + ((target >> shift) & 255) * 25 + 50) / 100;
        color | (value << shift)
    })
}
fn linked_text(out: &mut String, mut text: &str, actions: &mut Vec<Action>, files: &FileLinks<'_>) {
    while let Some((start, end, path)) = files.find(text) {
        rich_text(out, &text[..start]);
        link(out, actions, &text[start..end], Action::OpenPath(path));
        text = &text[end..];
    }
    rich_text(out, text);
}

// Format common Markdown locally; every fragment is escaped before reaching Rich Edit.
fn inline_markup(
    out: &mut String,
    mut line: &str,
    code_size: u32,
    actions: &mut Vec<Action>,
    files: &FileLinks<'_>,
) {
    while !line.is_empty() {
        let Some(start) = line.find(['*', '`']) else {
            linked_text(out, line, actions, files);
            break;
        };
        linked_text(out, &line[..start], actions, files);
        line = &line[start..];
        let (delimiter, style) = if line.starts_with("**") {
            ("**", Some(r"{\b "))
        } else if line.starts_with('`') {
            ("`", None)
        } else {
            rich_text(out, "*");
            line = &line[1..];
            continue;
        };
        let body = &line[delimiter.len()..];
        if let Some(end) = body.find(delimiter) {
            if let Some(style) = style {
                out.push_str(style);
            } else {
                let _ = write!(out, r"{{\f1\fs{code_size}\cf2 ");
            }
            if let Some(path) = (delimiter == "`")
                .then(|| files.target(&body[..end]))
                .flatten()
            {
                link(out, actions, &body[..end], Action::OpenPath(path));
            } else {
                linked_text(out, &body[..end], actions, files);
            }
            out.push('}');
            line = &body[end + delimiter.len()..];
        } else {
            rich_text(out, delimiter);
            line = body
        }
    }
}

fn link_target(url: &str, files: &FileLinks<'_>) -> Option<Action> {
    if web_url(url) {
        Some(Action::OpenLink(url.to_owned()))
    } else {
        files.markdown_target(url).map(Action::OpenPath)
    }
}

fn has_inline_link(line: &str, files: &FileLinks<'_>) -> bool {
    line.contains(['[', '<']) && Parser::new(line).any(|event| {
        matches!(event, Event::Start(Tag::Link { dest_url, .. }) if link_target(&dest_url, files).is_some())
    })
}

fn inline(
    out: &mut String,
    line: &str,
    code_size: u32,
    actions: &mut Vec<Action>,
    files: &FileLinks<'_>,
) {
    if !has_inline_link(line, files) {
        inline_markup(out, line, code_size, actions, files);
        return;
    }
    let mut in_link = false;
    for event in Parser::new(line) {
        match event {
            Event::Start(Tag::Link { dest_url, .. }) => {
                if let Some(target) = link_target(&dest_url, files) {
                    start_link(out, actions, target);
                    in_link = true;
                }
            }
            Event::End(TagEnd::Link) if in_link => {
                out.push_str("}}");
                in_link = false;
            }
            Event::Start(Tag::Strong) => out.push_str(r"{\b "),
            Event::Start(Tag::Emphasis) => out.push_str(r"{\i "),
            Event::End(TagEnd::Strong | TagEnd::Emphasis) => out.push('}'),
            Event::Code(code) => {
                let _ = write!(out, r"{{\f1\fs{code_size} ");
                if in_link {
                    rich_text(out, &code);
                } else if let Some(path) = files.target(&code) {
                    link(out, actions, &code, Action::OpenPath(path));
                } else {
                    linked_text(out, &code, actions, files);
                }
                out.push('}');
            }
            Event::Text(value) | Event::Html(value) | Event::InlineHtml(value) => {
                if in_link {
                    rich_text(out, &value);
                } else {
                    linked_text(out, &value, actions, files);
                }
            }
            Event::SoftBreak | Event::HardBreak => out.push_str(r"\line "),
            _ => {}
        }
    }
}

#[cfg(test)]
#[test]
fn markdown_local_path_and_web_link_get_distinct_click_targets() {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR"));
    let files = FileLinks::new(workspace);
    let mut rtf = String::new();
    let mut actions = Vec::new();
    inline(
        &mut rtf,
        "[Source](src/document.rs:18) and [Web](https://example.com/)",
        24,
        &mut actions,
        &files,
    );
    let [Action::OpenPath(path), Action::OpenLink(url)] = actions.as_slice() else {
        panic!("Expected one local link and one web link");
    };
    assert_eq!(path, &workspace.join("src/document.rs"));
    assert_eq!(url, "https://example.com/");
    assert!(rtf.contains("Source") && rtf.contains("Web"));
}

#[derive(Clone, Copy)]
struct ListItem<'a> {
    indent: i32,
    marker: &'a str,
    body: &'a str,
    body_column: i32,
}

fn leading_columns(line: &str) -> i32 {
    line.bytes()
        .take_while(|byte| matches!(byte, b' ' | b'\t'))
        .fold(0, |column, byte| {
            if byte == b'\t' {
                (column / 4 + 1) * 4
            } else {
                column + 1
            }
        })
}

fn list_item(line: &str) -> Option<ListItem<'_>> {
    let text = line.trim_start_matches([' ', '\t']);
    let first = text.chars().next()?;
    let end = if matches!(first, '-' | '*' | '+' | '•') {
        first.len_utf8()
    } else {
        let digits = text.bytes().take_while(u8::is_ascii_digit).count();
        if !(1..=9).contains(&digits) || !matches!(text.as_bytes().get(digits), Some(b'.' | b')')) {
            return None;
        }
        digits + 1
    };
    let marker = &text[..end];
    let rest = &text[end..];
    let body = rest
        .strip_prefix([' ', '\t'])?
        .trim_start_matches([' ', '\t']);
    let indent = leading_columns(line);
    Some(ListItem {
        indent,
        marker,
        body,
        body_column: indent + marker.chars().count() as i32 + leading_columns(rest),
    })
}

fn message(
    out: &mut String,
    body: &str,
    content_size: u32,
    code_size: u32,
    actions: &mut Vec<Action>,
    files: &FileLinks<'_>,
    paragraph_indent: Option<i32>,
) {
    let mut lines = body.lines();
    let mut first = true;
    let mut list_column = None;
    while let Some(line) = lines.next() {
        let trimmed = line.trim_start();
        let fence = trimmed
            .strip_prefix("~~~")
            .or_else(|| trimmed.strip_prefix("```"));
        if let Some(base) = paragraph_indent {
            if let Some(item) = list_item(line) {
                if list_column.is_some() {
                    out.push_str(r"\par}");
                } else if !first {
                    out.push_str(r"\par ");
                }
                let numbered = item.marker.as_bytes()[0].is_ascii_digit();
                let hang = if numbered {
                    (item.marker.len().max(3) as i32 + 1) * content_size as i32 * 4
                } else {
                    content_size as i32 * 10
                };
                let start = base + 240 + item.indent.min(24) * 120 + hang;
                let _ = write!(out, r"{{\pard\ql\li{start}\fi-{hang}\tx{start} ");
                if numbered {
                    rich_text(out, item.marker);
                } else {
                    out.push_str(r"\bullet ");
                }
                out.push_str(r"\tab ");
                inline(out, item.body, code_size, actions, files);
                list_column = Some(item.body_column);
                first = false;
                continue;
            }
            if let Some(column) = list_column.take() {
                if fence.is_none() && !trimmed.is_empty() && leading_columns(line) >= column {
                    out.push_str(r"\line ");
                    inline(
                        out,
                        line.trim_start_matches([' ', '\t']),
                        code_size,
                        actions,
                        files,
                    );
                    list_column = Some(column);
                    continue;
                }
                out.push_str(r"\par}");
                first = true;
            }
        }
        if !first {
            out.push_str(r"\line ");
        }
        first = false;
        if let Some(fence) = fence {
            let language = fence.split_whitespace().next().unwrap_or("Text");
            let mut code = Vec::new();
            for row in lines.by_ref() {
                let trimmed = row.trim_start();
                if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
                    break;
                }
                code.push(row);
            }
            let code = code.join("\n");
            let _ = write!(out, r"{{\f2\fs{}\cf2 ", content_size.saturating_sub(2));
            rich_text(out, language);
            out.push_str(r" \~\~ ");
            link(out, actions, "Copy code", Action::CopyCode(code.clone()));
            out.push_str(r"}\line ");
            let _ = write!(out, r"{{\f1\fs{code_size}\cf1 ");
            for (index, row) in code.lines().enumerate() {
                if index > 0 {
                    out.push_str(r"\line ");
                }
                linked_text(out, row, actions, files);
            }
            out.push('}');
        } else if let Some(heading) = line
            .strip_prefix("### ")
            .or_else(|| line.strip_prefix("## "))
            .or_else(|| line.strip_prefix("# "))
        {
            let _ = write!(out, r"{{\f2\fs{}\b ", content_size + 3);
            inline(out, heading, code_size, actions, files);
            out.push('}');
        } else if let Some(bullet) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
            out.push_str(r"\bullet\~ ");
            inline(out, bullet, code_size, actions, files);
        } else {
            inline(out, line, code_size, actions, files);
        }
    }
    if list_column.is_some() {
        out.push_str(r"\par}");
    } else if paragraph_indent.is_some() && !first {
        out.push_str(r"\par ");
    }
}
struct MarkdownTable<'a> {
    range: std::ops::Range<usize>,
    alignment: Vec<Alignment>,
    rows: Vec<(bool, Vec<&'a str>)>,
}

fn markdown_tables(body: &str) -> Vec<MarkdownTable<'_>> {
    if !body.contains('|') {
        return Vec::new();
    }
    let mut tables = Vec::new();
    let mut current: Option<MarkdownTable> = None;
    for (event, range) in Parser::new_ext(body, Options::ENABLE_TABLES).into_offset_iter() {
        match event {
            Event::Start(Tag::Table(alignment)) => {
                current = Some(MarkdownTable {
                    range,
                    alignment,
                    rows: Vec::new(),
                });
            }
            Event::Start(Tag::TableHead | Tag::TableRow) => {
                if let Some(table) = &mut current {
                    table
                        .rows
                        .push((matches!(event, Event::Start(Tag::TableHead)), Vec::new()));
                }
            }
            Event::Start(Tag::TableCell) => {
                if let Some((_, row)) = current.as_mut().and_then(|table| table.rows.last_mut()) {
                    row.push(body.get(range).unwrap_or("").trim());
                }
            }
            Event::End(TagEnd::Table) => {
                if let Some(mut table) = current.take() {
                    table.range.end = range.end;
                    tables.push(table);
                }
            }
            _ => {}
        }
    }
    tables
}

const TABLE_CELL_PADDING: i32 = 300;

fn cell_text(markdown: &str) -> String {
    let mut display = String::new();
    for event in Parser::new(markdown) {
        match event {
            Event::Text(text) | Event::Code(text) => display.push_str(&text),
            Event::SoftBreak | Event::HardBreak => display.push(' '),
            _ => {}
        }
    }
    display
}

fn table_boundaries(
    table: &MarkdownTable<'_>,
    width: i32,
    measure: impl Fn(&str) -> i32,
) -> Option<Vec<i32>> {
    let columns = table.alignment.len() as i32;
    let floor = (width / (2 * columns)).min(1440);
    let mut minimums = vec![floor; columns as usize];
    let mut natural_widths = vec![floor; columns as usize];
    for (header, cells) in &table.rows {
        for (index, cell) in cells.iter().take(columns as usize).enumerate() {
            let display = cell_text(cell);
            let longest_word = display.split_whitespace().map(&measure).max().unwrap_or(0);
            let measured = measure(&display);
            let full = if *header || cell.contains("**") {
                measured * 11 / 10
            } else {
                measured
            } + TABLE_CELL_PADDING;
            let aligned = matches!(table.alignment[index], Alignment::Center | Alignment::Right);
            let minimum = if columns >= 4 && (*header || (aligned && full <= width / 3)) {
                full
            } else {
                longest_word + TABLE_CELL_PADDING
            };
            minimums[index] = minimums[index].max(minimum.min(width / 2));
            natural_widths[index] = natural_widths[index].max(full.min(width));
        }
    }
    // Keep wide tables readable even when six narrow columns could technically fit.
    if columns >= 4
        && table.rows.len() > 1
        && minimums
            .iter()
            .zip(&natural_widths)
            .map(|(minimum, natural)| (*minimum).max(natural * 2 / 3))
            .sum::<i32>()
            > width
    {
        return None;
    }
    let extra = width - floor * columns;
    let required = minimums.iter().sum::<i32>() - floor * columns;
    if required > extra {
        for minimum in &mut minimums {
            *minimum = floor + (*minimum - floor) * extra / required;
        }
    }
    let flexible = width - minimums.iter().sum::<i32>();
    let weights = natural_widths
        .iter()
        .zip(&minimums)
        .map(|(natural, minimum)| (natural - minimum).max(1))
        .collect::<Vec<_>>();
    let total = weights.iter().sum::<i32>();
    let mut base = 0;
    let mut used = 0;
    Some(
        weights
            .into_iter()
            .zip(minimums)
            .map(|(weight, minimum)| {
                base += minimum;
                used += weight;
                base + flexible * used / total
            })
            .collect(),
    )
}

fn compact_table(
    out: &mut String,
    table: &MarkdownTable<'_>,
    width: i32,
    content: u32,
    code: u32,
    actions: &mut Vec<Action>,
    files: &FileLinks<'_>,
    measure: impl Fn(&str) -> i32,
) {
    let Some((_, headers)) = table.rows.first() else {
        return;
    };
    let labels: Vec<_> = headers.iter().map(|cell| cell_text(cell)).collect();
    if let Some(heading) = headers.first().filter(|cell| !cell.is_empty()) {
        let _ = write!(out, r"\pard\ql\sa60\f0\fs{content}\cf6\b ");
        inline(out, heading, code, actions, files);
        out.push_str(r"\b0\par ");
    }
    for (_, cells) in table.rows.iter().skip(1) {
        let _ = write!(
            out,
            r"\trowd\trleft0\trgaph105\clvertalt\clbrdrb\brdrs\brdrw8\brdrcf13\cellx{width}\pard\intbl\ql\li0\ri0\sb115\sa115\f0\fs{content}\cf1 "
        );
        let title = cells.first().filter(|cell| !cell.is_empty());
        if let Some(title) = title {
            out.push_str(r"{\b ");
            inline(out, title, code, actions, files);
            out.push_str(r"}\line ");
        }
        let mut line_width = 0;
        for (label, cell) in labels.iter().zip(cells).skip(1) {
            if cell.is_empty() {
                continue;
            }
            let gap = if line_width == 0 { 0 } else { 315 };
            let pair_width = measure(label) + measure(&cell_text(cell)) * 11 / 10 + 100;
            if gap > 0 {
                if line_width + gap + pair_width > width - TABLE_CELL_PADDING {
                    out.push_str(r"\line ");
                    line_width = 0;
                } else {
                    out.push_str(r"\~\~\~ ");
                    line_width += gap;
                }
            }
            if !label.is_empty() {
                out.push_str(r"{\cf6 ");
                rich_text(out, label);
                out.push_str(r"}\~ ");
            }
            inline(out, cell, code, actions, files);
            line_width += pair_width;
        }
        out.push_str(r"\cell\row ");
    }
    out.push_str(r"\pard ");
}

// Scheduled tasks persist their delivery envelope as assistant text. Only unwrap
// complete replies so XML examples, prompts, and ordinary messages stay intact.
fn heartbeat_message(body: &str) -> Option<&str> {
    let fields = body
        .trim()
        .strip_prefix("<heartbeat>")?
        .strip_suffix("</heartbeat>")?;
    let (id, fields) = fields
        .trim_start()
        .strip_prefix("<automation_id>")?
        .split_once("</automation_id>")?;
    let id = id.trim();
    if id.is_empty()
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return None;
    }
    let (decision, fields) = fields
        .trim_start()
        .strip_prefix("<decision>")?
        .split_once("</decision>")?;
    if !matches!(decision.trim(), "NOTIFY" | "DONT_NOTIFY") {
        return None;
    }
    let message = fields
        .trim()
        .strip_prefix("<message>")?
        .strip_suffix("</message>")?;
    (!message.contains("</message>")).then(|| message.trim_matches(['\r', '\n']))
}

#[cfg(test)]
#[test]
fn automation_transcript_displays_the_message_from_saved_and_live_replies() {
    let message = "Inkling 2 Mini has been reported as released, but its details still need verification. The site has not been updated.";
    let wrapped = format!(
        "<heartbeat>\n  <automation_id>update-model-signal-news</automation_id>\n  <decision>NOTIFY</decision>\n  <message>{message}</message>\n</heartbeat>"
    );
    let render = |history: &History| unsafe { transcript(0, history, Path::new("."), None, true).rtf };
    let saved = History::load(
        &json!({"turns":[{"id":"scheduled","status":"completed","items":[
            {"id":"reply","type":"agentMessage","phase":"final_answer","text":wrapped}
        ]}]}),
    );
    assert_eq!(saved.messages[0].2, wrapped);

    let mut live = History::load(&Value::Null);
    let (start, rest) = wrapped.split_at(wrapped.find(message).unwrap());
    live.update("reply", "Codex", start, true);
    live.update("reply", "Codex", rest, true);
    for output in [render(&saved), render(&live)] {
        assert!(output.contains(message));
        for marker in [
            "<heartbeat>",
            "<decision>",
            "<message>",
            "update-model-signal-news",
        ] {
            assert!(!output.contains(marker));
        }
    }
    for literal in [
        format!("~~~xml\n{wrapped}\n~~~"),
        format!("Example:\n{wrapped}"),
        wrapped.replace("NOTIFY", "UNKNOWN"),
    ] {
        assert_eq!(heartbeat_message(&literal), None);
    }
    assert_eq!(
        heartbeat_message(&wrapped.replace("NOTIFY", "DONT_NOTIFY")),
        Some(message)
    );
    let prompt = History::load(&json!({"turns":[{"items":[
        {"id":"prompt","type":"userMessage","content":[{"type":"text","text":wrapped}]}
    ]}]}));
    assert!(render(&prompt).contains("<heartbeat>"));
}

fn assistant_message(
    out: &mut String,
    body: &str,
    width: i32,
    content: u32,
    code: u32,
    actions: &mut Vec<Action>,
    files: &FileLinks<'_>,
    measure: impl Fn(&str) -> i32,
) {
    let body = heartbeat_message(body).unwrap_or(body);
    let mut offset = 0;
    if body.contains("\x60\x60\x60") || body.contains("~~~") {
        let mut depth = 0;
        let mut block = None;
        for (event, range) in Parser::new(body).into_offset_iter() {
            match event {
                Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(info))) if depth == 0 => {
                    block = Some((range.start, info, String::new()));
                    depth += 1;
                }
                Event::Start(_) => depth += 1,
                Event::Text(text) => {
                    if let Some((_, _, body)) = &mut block {
                        body.push_str(&text);
                    }
                }
                Event::End(end) => {
                    depth -= 1;
                    if end != TagEnd::CodeBlock {
                        continue;
                    }
                    if let Some((start, info, body_code)) = block.take() {
                        let prose = body[offset..start].trim_matches(['\r', '\n']);
                        assistant_prose(out, prose, width, content, code, actions, files, &measure);
                        let language = info.split_whitespace().next().unwrap_or("Text");
                        let body_code = body_code.strip_suffix('\n').unwrap_or(&body_code);
                        code_panel(
                            out, language, body_code, width, content, code, actions, files,
                        );
                        offset = range.end;
                    }
                }
                _ => {}
            }
        }
    }
    let after = &body[offset..];
    let after = if offset == 0 {
        after
    } else {
        after.trim_start_matches(['\r', '\n'])
    };
    assistant_prose(out, after, width, content, code, actions, files, measure);
}

fn code_panel(
    out: &mut String,
    language: &str,
    code: &str,
    width: i32,
    content_size: u32,
    code_size: u32,
    actions: &mut Vec<Action>,
    files: &FileLinks<'_>,
) {
    let caption_size = content_size.saturating_sub(2);
    let controls = width - 585;
    let _ = write!(
        out,
        r"\trowd\trgaph180\clbrdrl\brdrnil\clbrdrr\brdrnil\clbrdrt\brdrnil\clbrdrb\brdrnil\clcbpat14\cellx{width}\pard\intbl\ql\sb125\sa260\tqr\tx{controls}\f3\fs{caption_size}\cf2\b "
    );
    rich_text(out, &language.chars().take(28).collect::<String>());
    out.push_str(r"\f0\b0\tab ");
    code_action(
        out,
        actions,
        CODE_COPY_MARKER,
        Action::CopyCode(code.to_owned()),
    );
    out.push_str(r"\f3\~\~\~\~\~\~\~\~\~\~\f0 ");
    code_action(
        out,
        actions,
        CODE_SAVE_MARKER,
        Action::SaveCode {
            code: code.to_owned(),
            language: language.to_owned(),
        },
    );
    let _ = write!(
        out,
        r"\cell\row\trowd\trgaph180\clbrdrl\brdrnil\clbrdrr\brdrnil\clbrdrt\brdrnil\clbrdrb\brdrnil\clcbpat15\cellx{width}\pard\intbl\ql\sb165\sa165\f3\fs{code_size}\cf1 "
    );
    for (index, row) in code.split('\n').enumerate() {
        if index > 0 {
            out.push_str(r"\line ");
        }
        linked_text(out, row, actions, files);
    }
    out.push_str(r"\cell\row\pard ");
}

fn code_action(out: &mut String, actions: &mut Vec<Action>, marker: u16, action: Action) {
    let index = actions.len();
    actions.push(action);
    let _ = write!(out, r"{{\v\u{marker}?{index}\u{WORK_END}?}}\f3 ");
    // Reserve layout space without putting a second caption into Rich Edit.
    for _ in 0..CODE_ACTION_SPACES {
        out.push_str(r"\~");
    }
    out.push_str(r"\f0 ");
}

fn assistant_prose(
    out: &mut String,
    body: &str,
    width: i32,
    content: u32,
    code: u32,
    actions: &mut Vec<Action>,
    files: &FileLinks<'_>,
    measure: impl Fn(&str) -> i32,
) {
    let mut offset = 0;
    for table in markdown_tables(body) {
        let columns = table.alignment.len();
        if columns == 0 || columns > 16 {
            continue;
        }
        let before = body[offset..table.range.start].trim_matches(['\r', '\n']);
        if !before.is_empty() {
            let _ = write!(out, r"\pard\ql\sa120\f0\fs{content}\cf1 ");
            message(out, before, content, code, actions, files, Some(0));
        }
        let Some(boundaries) = table_boundaries(&table, width, &measure) else {
            compact_table(out, &table, width, content, code, actions, files, &measure);
            offset = table.range.end;
            continue;
        };
        for (header, cells) in &table.rows {
            out.push_str(r"\trowd\trleft0\trgaph105");
            for boundary in &boundaries {
                let _ = write!(
                    out,
                    r"\clvertalt\clbrdrb\brdrs\brdrw8\brdrcf13\cellx{boundary}"
                );
            }
            for (index, alignment) in table.alignment.iter().enumerate() {
                let align = match alignment {
                    Alignment::Right => "qr",
                    Alignment::Center => "qc",
                    _ => "ql",
                };
                let weight = if *header { r"\b" } else { r"\b0" };
                let _ = write!(
                    out,
                    r"\pard\intbl\{align}\li0\ri0\sb90\sa90\f0\fs{content}\cf1{weight} "
                );
                if let Some(cell) = cells.get(index) {
                    inline(out, cell, code, actions, files);
                }
                out.push_str(r"\cell ");
            }
            out.push_str(r"\row\b0 ");
        }
        out.push_str(r"\pard ");
        offset = table.range.end;
    }
    let after = if offset == 0 {
        body
    } else {
        body[offset..].trim_start_matches(['\r', '\n'])
    };
    // Emit a paragraph break only for prose. After a final table row, a
    // break can make Rich Edit absorb following messages into the table.
    if !after.is_empty() {
        let spacing = if offset == 0 { "" } else { r"\sb120" };
        let _ = write!(out, r"\pard\ql{spacing}\f0\fs{content}\cf1\b0 ");
        message(out, after, content, code, actions, files, Some(0));
    }
}

#[cfg(test)]
#[test]
fn markdown_tables_keep_cell_markdown_alignment_and_ignore_code_fences() {
    let body = "Before\n\n| File | Count |\n| --- | ---: |\n| \x60src/main.rs\x60 | 3 |\n\nAfter\n\n~~~text\n| X |\n| --- |\n~~~";
    let tables = markdown_tables(body);
    assert_eq!(tables.len(), 1);
    assert_eq!(
        tables[0].rows,
        vec![
            (true, vec!["File", "Count"]),
            (false, vec!["\x60src/main.rs\x60", "3"])
        ]
    );
    assert_eq!(tables[0].alignment[1], Alignment::Right);
}

#[cfg(test)]
#[test]
fn seller_table_gives_most_space_to_the_deal_instead_of_the_url() {
    let table = markdown_tables(
        "| Seller | Bundle deal |\n|---|---|\n| [North Pier](https://example.com/store/north-pier/seasonal-offers) | Trial pack: **$3.60 for 18**, down from $8.10. Limited quantity. |\n| [West Point](https://example.org/catalog/clearance/assorted-bundles) | **Up to 20% off** selected bundles, including assorted starter kits and full packs from **$11.99**. |",
    );
    let boundaries =
        table_boundaries(&table[0], 7800, |text| text.chars().count() as i32 * 105).unwrap();
    assert!(boundaries[0] >= 1440 && boundaries[0] < 2600);
    assert_eq!(boundaries[1], 7800);
}

fn work_caption(summary: &WorkSummary) -> String {
    let label = summary.duration_ms.map_or_else(
        || "Work details".into(),
        |ms| {
            let seconds = ms.div_ceil(1000);
            if seconds >= 60 {
                format!("Worked for {}m {}s", seconds / 60, seconds % 60)
            } else {
                format!("Worked for {seconds}s")
            }
        },
    );
    format!("{label}  {}", if summary.expanded { "⌄" } else { "›" })
}
fn half_points(pixels: u32) -> u32 {
    (pixels * 3).div_ceil(2)
}

fn question_card(
    out: &mut String,
    actions: &mut Vec<Action>,
    history: &History,
    item: &str,
    content: u32,
) {
    let Some(questions) = history.async_questions.get(item) else {
        return;
    };
    for (index, question) in questions.iter().enumerate() {
        if question.title.is_empty() {
            continue;
        }
        let key = questions::answer_key(item, index);
        let _ = write!(out, r"\pard\ql\li240\sb150\sa85\f0\fs{content}\cf1\b ");
        rich_text(out, &question.title);
        out.push_str(r"\b0\par ");
        if history.question_answers.contains_key(&key) {
            out.push_str(r"\pard\ql\li240\sa60\cf6 Answered\par ");
        }
    }
    if history.has_open_questions(item) {
        out.push_str(r"\pard\ql\li240\sb70\sa95\b ");
        link(
            out,
            actions,
            "Open question panel",
            Action::OpenQuestion(item.to_owned()),
        );
        out.push_str(r"\b0\par ");
    }
}
pub(super) const PROMPT_BOTTOM_PADDING: i32 = 16;
pub(super) const PROMPT_CONTENT_INSET: i32 = 15;
pub(super) const PROMPT_COPY_WIDTH: i32 = 32;
pub(super) const PROMPT_COPY_HEIGHT: i32 = 26;
pub(super) const PROMPT_COPY_GAP: i32 = 3;
pub(super) const PROMPT_COPY_INSET: i32 = 6;
pub(super) const PROMPT_IMAGE_TOP: i32 = 8;
pub(super) const PROMPT_IMAGE_BOTTOM: i32 = 2;
pub(super) const PROMPT_IMAGE_GAP: i32 = 4;

fn visible_prompt_line<'a>(line: &'a str, files: &FileLinks<'_>) -> Cow<'a, str> {
    if has_inline_link(line, files) {
        return Cow::Owned(
            Parser::new(line)
                .filter_map(|event| match event {
                    Event::Text(part)
                    | Event::Code(part)
                    | Event::Html(part)
                    | Event::InlineHtml(part) => Some(part),
                    _ => None,
                })
                .fold(String::new(), |mut text, part| {
                    text.push_str(&part);
                    text
                }),
        );
    }
    if !line.contains(['*', '`']) {
        return Cow::Borrowed(line);
    }
    let mut visible = String::with_capacity(line.len());
    let mut tail = line;
    while let Some(start) = tail.find(['*', '`']) {
        visible.push_str(&tail[..start]);
        tail = &tail[start..];
        let marker = if tail.starts_with("**") {
            "**"
        } else if tail.starts_with('`') {
            "`"
        } else {
            "*"
        };
        tail = &tail[marker.len()..];
        if marker != "*" {
            if let Some(end) = tail.find(marker) {
                visible.push_str(&tail[..end]);
                tail = &tail[end + marker.len()..];
                continue;
            }
        }
        visible.push_str(marker);
    }
    visible.push_str(tail);
    Cow::Owned(visible)
}

pub fn clean_user_text(text: &str, images: bool) -> String {
    if !images {
        return text.to_owned();
    }
    let mut body = text;
    if body
        .trim_start()
        .starts_with("# Files mentioned by the user:")
    {
        if let Some((header, request)) = body.split_once("\n## My request:") {
            if header.contains("Image attachment: true") && header.contains("codex-clipboard-") {
                body = request.trim_start_matches(['\r', '\n']);
            }
        }
    }
    body.lines()
        .filter(|line| {
            !(line.trim_start().starts_with("<image name=[Image #")
                && line.contains("codex-clipboard-"))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn reserve_picture(out: &mut String, index: usize) {
    let _ = write!(out, r"{{\v\u{IMAGE_MARKER}?{index}\u{IMAGE_END}?}}\~");
}

fn generated_gallery(
    out: &mut String,
    actions: &mut Vec<Action>,
    rows: &mut Vec<Vec<images::Picture>>,
    id: &str,
    gallery: &images::Gallery,
    width: i32,
    dpi: i32,
) {
    let Some((_, primary)) = gallery.pictures.get(gallery.selected) else {
        return;
    };
    let available = width.min(550);
    let (width, height) =
        gallery.pictures[0]
            .1
            .preview(false)
            .map_or((available, available.min(420)), |preview| {
                let scale = (f64::from(available) / f64::from(preview.width))
                    .min(420.0 / f64::from(preview.height));
                (
                    (f64::from(preview.width) * scale).round().max(1.0) as i32,
                    (f64::from(preview.height) * scale).round().max(1.0) as i32,
                )
            });
    let mut append_row = |row: Vec<images::Picture>, height| {
        let pixels = height + PROMPT_IMAGE_TOP + PROMPT_IMAGE_BOTTOM;
        let line = pixels * 1440 / dpi;
        let _ = write!(out, r"\pard\ql\sl-{line}\slmult0\fs2 ");
        reserve_picture(out, rows.len());
        out.push_str(r"\par ");
        rows.push(row);
    };
    let action = actions.len();
    actions.push(Action::ViewImage(id.into()));
    append_row(
        vec![images::Picture::Generated {
            image: primary.clone(),
            size: (width, height),
            action,
            primary: true,
            selected: false,
        }],
        height,
    );
    if gallery.pictures.len() <= 1 {
        return;
    }
    let tile = available.min(66);
    let per_row = ((available + PROMPT_IMAGE_GAP) / (tile + PROMPT_IMAGE_GAP)).max(1) as usize;
    for (row, pictures) in gallery.pictures.chunks(per_row).enumerate() {
        let tiles = pictures
            .iter()
            .enumerate()
            .map(|(index, (_, image))| {
                let index = row * per_row + index;
                let action = actions.len();
                actions.push(Action::SelectImage(id.into(), index));
                images::Picture::Generated {
                    image: image.clone(),
                    size: (tile, 58),
                    action,
                    primary: false,
                    selected: gallery.selected == index,
                }
            })
            .collect();
        append_row(tiles, 58);
    }
}

pub unsafe fn image_anchors(edit: H, count: usize) -> Vec<(usize, isize)> {
    use windows::{
        core::PCWSTR,
        Win32::UI::Controls::RichEdit::{CHARRANGE, EM_FINDTEXTEXW, EM_GETTEXTRANGE, FINDTEXTEXW},
    };
    let marker = [IMAGE_MARKER, 0];
    let mut query = FINDTEXTEXW {
        chrg: CHARRANGE {
            cpMin: 0,
            cpMax: -1,
        },
        lpstrText: PCWSTR(marker.as_ptr()),
        ..Default::default()
    };
    let mut result = Vec::with_capacity(count);
    while result.len() < count {
        let start = SendMessageW(edit, EM_FINDTEXTEXW, 1, &mut query as *mut _ as isize);
        if start < 0 || start >= i32::MAX as isize - 23 {
            break;
        }
        query.chrg.cpMin = start as i32 + 1;
        let mut units = [0u16; 24];
        let range = TextRange {
            first: start as i32 + 1,
            last: start as i32 + 23,
            buffer: units.as_mut_ptr(),
        };
        SendMessageW(edit, EM_GETTEXTRANGE, 0, &range as *const _ as isize);
        let Some(end) = units.iter().position(|&unit| unit == IMAGE_END) else {
            continue;
        };
        let Ok(index) = String::from_utf16_lossy(&units[..end]).parse::<usize>() else {
            continue;
        };
        if index < count {
            let anchor = start + end as isize + 2;
            result.push((index, anchor));
            query.chrg.cpMin = (anchor + 1) as i32;
        }
    }
    result
}

pub unsafe fn reveal_search_hit(edit: H, query: &str, occurrence: usize) -> bool {
    use windows::{
        core::PCWSTR,
        Win32::UI::Controls::RichEdit::{CHARRANGE, EM_FINDTEXTEXW, EM_HIDESELECTION, FINDTEXTEXW},
    };
    let find = |needle: &[u16], from, to| {
        let mut request = FINDTEXTEXW {
            chrg: CHARRANGE { cpMin: from, cpMax: to },
            lpstrText: PCWSTR(needle.as_ptr()),
            ..Default::default()
        };
        (SendMessageW(edit, EM_FINDTEXTEXW, 1, (&mut request as *mut FINDTEXTEXW) as isize) >= 0)
            .then_some(request.chrgText)
    };
    let Some(start) = find(&[SEARCH_START, 0], 0, -1) else { return false };
    let Some(end) = find(&[SEARCH_END, 0], start.cpMax, -1) else { return false };
    let needle = wide(query);
    let mut from = start.cpMax;
    let mut match_range = CHARRANGE { cpMin: from, cpMax: from };
    for _ in 0..=occurrence {
        let Some(found) = find(&needle, from, end.cpMin) else { break };
        match_range = found;
        from = found.cpMax;
    }
    SendMessageW(edit, EM_SETSEL, match_range.cpMin as usize, match_range.cpMax as isize);
    SendMessageW(edit, EM_SCROLLCARET, 0, 0);
    SendMessageW(edit, EM_HIDESELECTION, 0, 0);
    true
}

/// Rich Edit paints a one-cell table as a shaded prompt while keeping every
/// message selectable in the same document. The row boundary uses the actual
/// formatting width so the prompt aligns with the column when the window resizes.
pub unsafe fn transcript(window: H, history: &History, workspace: &Path, search_item: Option<&str>, branch_replies: bool) -> Rendered {
    let files = FileLinks::new(workspace);
    let (content_px, code_px) = theme::font_sizes();
    let (content, code) = (half_points(content_px), half_points(code_px));
    let mut rect: RECT = zeroed();
    SendMessageW(window, EM_GETRECT, 0, (&mut rect as *mut RECT) as isize);
    let width = (rect.right - rect.left).max(72);
    let dpi = windows_sys::Win32::UI::HiDpi::GetDpiForWindow(window).max(96) as i32;
    let twips = |pixels: i32| pixels * 1440 / dpi;
    let gutter = twips(PROMPT_CONTENT_INSET);
    let horizontal_padding = 16;
    let right_inset_px = 3;
    let right_padding = twips(right_inset_px);
    let vertical_padding = twips(12);
    let dc = GetDC(window);
    let face = theme::general(|settings| settings.content_face.name());
    let font = app_font(face, (content as i32 * dpi + 72) / 144, 400);
    let previous = if dc != 0 && font != 0 {
        SelectObject(dc, font)
    } else {
        0
    };

    let mut out = header();
    let mut actions = Vec::new();
    let mut prompt_index = 0;
    let mut rendered_picture_rows = Vec::new();
    let mut prompts_without_copy = Vec::new();
    let copy_space = twips(PROMPT_COPY_GAP + PROMPT_COPY_HEIGHT + 4);
    let mut previous_has_copy = false;
    let mut previous_reply_copy = false;
    for (i, (id, speaker, body)) in history
        .messages
        .iter()
        .skip(history.messages.len().saturating_sub(history.shown))
        .enumerate()
    {
        let work = history.work.get(id);
        let search_target = search_item == Some(id.as_str());
        if i != 0 && !previous_reply_copy {
            let gap = if work.is_some() {
                44
            } else if speaker == "You" {
                40
            } else {
                28
            };
            if previous_has_copy {
                let space = copy_space.max(gap * 10);
                let _ = write!(out, r"\pard\ql\sl-{space}\slmult0\fs2\par\pard ");
            } else {
                let _ = write!(out, r"\pard\ql\fs{gap}\par ");
            }
        }
        previous_has_copy = false;
        previous_reply_copy = false;
        if let Some(gallery) = history.galleries.get(id) {
            generated_gallery(
                &mut out,
                &mut actions,
                &mut rendered_picture_rows,
                id,
                gallery,
                width,
                dpi,
            );
            continue;
        }
        if speaker == "You" {
            let body = body.trim_end_matches(['\r', '\n', '\t', ' ']);
            let pictures = history
                .prompt_images
                .get(id)
                .map(Vec::as_slice)
                .unwrap_or_default();
            let image_only = body.is_empty() && !pictures.is_empty();
            previous_has_copy = !body.is_empty()
                && !Parser::new(body).any(|event| matches!(event, Event::Start(Tag::CodeBlock(_))));
            if !previous_has_copy {
                prompts_without_copy.push(prompt_index);
            }
            let bottom_padding = twips(if image_only { 2 } else { PROMPT_BOTTOM_PADDING });
            let min_width = (2 * horizontal_padding + 4).min(width);
            let max_width = (width * 2 / 3).max(min_width);
            let image_capacity = (max_width - 2 * horizontal_padding - right_inset_px).max(1);
            let mut image_rows: Vec<Vec<std::rc::Rc<images::Thumbnail>>> = Vec::new();
            let mut row_width = 0;
            let mut image_row_width = 0;
            for picture in pictures {
                let Some(picture) = picture else {
                    image_rows.push(Vec::new());
                    row_width = 0;
                    image_row_width = image_row_width.max(125);
                    continue;
                };
                if row_width == 0 || row_width + PROMPT_IMAGE_GAP + picture.width > image_capacity {
                    image_rows.push(Vec::new());
                    row_width = picture.width;
                } else {
                    row_width += PROMPT_IMAGE_GAP + picture.width;
                }
                image_rows.last_mut().unwrap().push(picture.clone());
                image_row_width = image_row_width.max(row_width);
            }
            let text_width = if dc == 0 {
                max_width
            } else {
                let mut fenced = false;
                body.lines()
                    .map(|line| {
                        let trimmed = line.trim_start();
                        if trimmed.starts_with("~~~") || trimmed.starts_with("```") {
                            fenced = !fenced;
                            return if fenced { 100 } else { 0 };
                        }
                        let visible = if fenced {
                            Cow::Borrowed(line)
                        } else {
                            visible_prompt_line(line, &files)
                        };
                        let text: Vec<_> = visible.encode_utf16().take(256).collect();
                        let mut size: SIZE = zeroed();
                        GetTextExtentPoint32W(dc, text.as_ptr(), text.len() as i32, &mut size);
                        if !fenced && line.contains("**") {
                            (size.cx * 108 + 99) / 100
                        } else {
                            size.cx
                        }
                    })
                    .max()
                    .unwrap_or(0)
            };
            let bubble_width = (text_width.max(image_row_width) + 2 * horizontal_padding)
                .clamp(min_width, max_width);
            let left = twips(width - bubble_width);
            let right = twips(width);
            let _ = write!(
                out,
                r"\trowd\trleft{left}\trgaph{gutter}\clbrdrt\brdrnil\clbrdrl\brdrnil\clbrdrb\brdrnil\clbrdrr\brdrnil\clcbpat10\cellx{right}"
            );
            let image_row_count = image_rows.len();
            for (i, row) in image_rows.into_iter().enumerate() {
                let before = if i == 0 { vertical_padding } else { 0 };
                let last = i + 1 == image_row_count && body.is_empty();
                let after = if last { bottom_padding } else { 0 };
                let _ = write!(
                    out,
                    r"\pard\intbl\ql\li0\fi0\ri{right_padding}\sb{before}\sa{after}\f0\fs{content}\cf1 "
                );
                if i == 0 {
                    let _ = write!(
                        out,
                        r"{{\v\u{PROMPT_MARKER}?{prompt_index}\u{PROMPT_END}?}}"
                    );
                }
                if let Some(height) = row.iter().map(|picture| picture.height).max() {
                    let line_height = twips(height + PROMPT_IMAGE_TOP + PROMPT_IMAGE_BOTTOM);
                    let _ = write!(out, r"\sl-{line_height}\slmult0 ");
                    reserve_picture(&mut out, rendered_picture_rows.len());
                    rendered_picture_rows
                        .push(row.into_iter().map(images::Picture::Prompt).collect());
                } else {
                    rich_text(&mut out, "Image attachment");
                }
                if !last {
                    out.push_str(r"\par ");
                }
            }
            if !image_only {
                let before = if pictures.is_empty() {
                    vertical_padding
                } else {
                    0
                };
                let _ = write!(
                    out,
                    r"\pard\intbl\ql\li0\fi0\ri{right_padding}\sb{before}\sa{bottom_padding}\f0\fs{content}\cf1 "
                );
                if pictures.is_empty() {
                    let _ = write!(
                        out,
                        r"{{\v\u{PROMPT_MARKER}?{prompt_index}\u{PROMPT_END}?}}"
                    );
                }
            }
            if search_target {
                let _ = write!(out, r"{{\v\u{SEARCH_START}?}}");
            }
            message(&mut out, body, content, code, &mut actions, &files, None);
            if search_target {
                let _ = write!(out, r"{{\v\u{SEARCH_END}?}}");
            }
            out.push_str(r"\cell\row ");
            prompt_index += 1;
        } else {
            let reply = heartbeat_message(body).unwrap_or(body);
            let copy_reply = speaker == "Codex" && !reply.trim().is_empty();
            if copy_reply {
                let _ = write!(
                    out,
                    r"\pard\ql\sl-1\slmult0\f0\fs2 {{\v\u{REPLY_START}?}}\~\par\pard "
                );
            }
            if let Some(summary) = work {
                let _ = write!(out, r"\pard\ql\f0\fs{} ", content.saturating_sub(2));
                let action = actions.len();
                actions.push(Action::ToggleWork(id.clone()));
                let _ = write!(
                    out,
                    r"{{\v\u{WORK_MARKER}?{action}\u{WORK_END}?}}\cf12\ulnone "
                );
                rich_text(&mut out, &work_caption(summary));
                out.push_str(r"\par ");
                if summary.expanded {
                    for line in &summary.lines {
                        let _ = write!(
                            out,
                            r"\pard\ql\li240\f0\fs{}\cf6 ",
                            content.saturating_sub(2)
                        );
                        message(
                            &mut out,
                            heartbeat_message(line).unwrap_or(line),
                            content.saturating_sub(2),
                            code,
                            &mut actions,
                            &files,
                            Some(240),
                        );
                    }
                    if summary.lines.is_empty() {
                        out.push_str(r"\pard\ql\li240\cf6 No public activity was recorded.\par ");
                    }
                }
                out.push_str(r"\pard\ql\fs12\par ");
            }
            if search_target {
                let _ = write!(out, r"{{\v\u{SEARCH_START}?}}");
            }
            assistant_message(
                &mut out,
                body,
                twips(width),
                content,
                code,
                &mut actions,
                &files,
                |text| {
                    let wide: Vec<_> = text.encode_utf16().take(256).collect();
                    let mut size: SIZE = zeroed();
                    if dc != 0
                        && GetTextExtentPoint32W(dc, wide.as_ptr(), wide.len() as i32, &mut size)
                            != 0
                    {
                        twips(size.cx)
                    } else {
                        wide.len() as i32 * 105
                    }
                },
            );
            if search_target {
                let _ = write!(out, r"{{\v\u{SEARCH_END}?}}");
            }
            question_card(&mut out, &mut actions, history, id, content);
            if copy_reply {
                let action = actions.len();
                actions.push(Action::CopyReply(reply.to_owned()));
                let marker = if let Some(turn) = history.reply_turns.get(id).filter(|_| branch_replies) {
                    actions.push(Action::BranchReply(turn.clone()));
                    REPLY_COPY_AND_BRANCH
                } else {
                    REPLY_COPY
                };
                let _ = write!(
                    out,
                    r"\pard\ql\sl-{copy_space}\slmult0\f0\fs2 \~{{\v\u{marker}?{action}\u{REPLY_END}?}}\par\pard "
                );
                previous_reply_copy = true;
            }
        }
    }
    if previous_has_copy {
        let _ = write!(out, r"\pard\ql\sl-{copy_space}\slmult0\fs2\par\pard ");
    }
    if previous != 0 {
        SelectObject(dc, previous);
    }
    if font != 0 {
        DeleteObject(font);
    }
    if dc != 0 {
        ReleaseDC(window, dc);
    }
    out.push('}');
    Rendered {
        rtf: out,
        actions,
        prompt_width: (prompt_index > 0).then_some(width),
        picture_rows: rendered_picture_rows,
        prompts_without_copy,
    }
}
pub fn diff(text: &str) -> String {
    let hide_marker = theme::workflow(|settings| settings.color_diff_markers);
    let mut out = header();
    let _ = write!(out, r"\pard\f1\fs{} ", half_points(theme::font_sizes().1));
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            out.push_str(r"\line ")
        }
        let header =
            line.starts_with("+++ ") || line.starts_with("--- ") || line.starts_with("diff --git");
        let added = !header && line.starts_with('+');
        let removed = !header && line.starts_with('-');
        let format = if header {
            r"\cf1\highlight0\b "
        } else if added {
            r"\cf4\highlight7\b0 "
        } else if removed {
            r"\cf5\highlight8\b0 "
        } else if line.starts_with("@@") {
            r"\cf2\highlight0\b "
        } else {
            r"\cf6\highlight0\b0 "
        };
        out.push_str(format);
        if hide_marker && (added || removed) {
            rich_text(&mut out, &line[1..]);
        } else {
            rich_text(&mut out, line);
        }
    }
    out.push('}');
    out
}
pub unsafe fn display(h: H, mut rtf: String) {
    rtf.push('\0');
    let opts = SetText {
        flags: 0,
        codepage: 65001,
    };
    SendMessageW(
        h,
        EM_SETTEXTEX,
        &opts as *const _ as usize,
        rtf.as_ptr() as isize,
    );
    index_copy_markers(h);
}
