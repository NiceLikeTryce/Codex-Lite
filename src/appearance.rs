use super::*;
use std::sync::OnceLock;
use windows_sys::Win32::Graphics::GdiPlus::*;
const fn rgb(r: u32, g: u32, b: u32) -> u32 {
    r | (g << 8) | (b << 16)
}
pub(super) const COLUMN_LEFT_PADDING: i32 = 12;
pub const CANVAS: u32 = rgb(6, 15, 34);
const NAV: u32 = rgb(8, 24, 44);
pub const SURFACE: u32 = rgb(14, 32, 55);
pub const COMPOSER: u32 = rgb(15, 32, 55);
pub(super) const INK: u32 = rgb(223, 242, 248);
const MUTED: u32 = rgb(152, 192, 207);
const ACCENT: u32 = rgb(124, 212, 240);
const EDGE: u32 = rgb(35, 79, 101);
const NAV_INK: u32 = rgb(211, 235, 242);
fn argb(color: u32) -> u32 {
    opaque_argb(theme::color(color))
}
fn opaque_argb(color: u32) -> u32 {
    0xff000000 | (color & 255) << 16 | (color & 0xff00) | (color >> 16)
}
unsafe fn smooth(dc: HDC, paint: impl FnOnce(*mut GpGraphics)) -> bool {
    static READY: OnceLock<bool> = OnceLock::new();
    if !READY.get_or_init(|| {
        // The renderer lives for the lifetime of the process.
        let mut token = 0;
        let startup = GdiplusStartupInput {
            GdiplusVersion: 1,
            ..zeroed()
        };
        GdiplusStartup(&mut token, &startup, std::ptr::null_mut()) == 0
    }) {
        return false;
    }
    let mut graphics = std::ptr::null_mut();
    if GdipCreateFromHDC(dc, &mut graphics) != 0 {
        return false;
    }
    GdipSetSmoothingMode(graphics, SmoothingModeAntiAlias8x8);
    paint(graphics);
    GdipDeleteGraphics(graphics);
    true
}
unsafe fn stroke(color: u32, width: f32, paint: impl FnOnce(*mut GpPen)) {
    let mut pen = std::ptr::null_mut();
    if GdipCreatePen1(color, width, UnitPixel, &mut pen) == 0 {
        GdipSetPenStartCap(pen, LineCapRound);
        GdipSetPenEndCap(pen, LineCapRound);
        GdipSetPenLineJoin(pen, LineJoinRound);
        paint(pen);
        GdipDeletePen(pen);
    }
}
pub unsafe fn text_width(control: H) -> i32 {
    let dc = GetDC(control);
    if dc == 0 {
        return 0;
    }
    let font = SelectObject(dc, SendMessageW(control, WM_GETFONT, 0, 0));
    let caption = wide(&text(control));
    let mut size: SIZE = zeroed();
    GetTextExtentPoint32W(dc, caption.as_ptr(), caption.len() as i32 - 1, &mut size);
    SelectObject(dc, font);
    ReleaseDC(control, dc);
    size.cx
}

fn icon_center(rect: RECT) -> (f32, f32) {
    (
        (rect.left + rect.right) as f32 / 2.0,
        (rect.top + rect.bottom) as f32 / 2.0,
    )
}

unsafe fn icon_highlight(dc: HDC, rect: RECT, background: u32, strength: u32) {
    let (center_x, center_y) = icon_center(rect);
    let radius = (rect.right - rect.left)
        .min(rect.bottom - rect.top)
        .saturating_sub(4) as f32
        / 2.0;
    let bounds = RECT {
        left: (center_x - radius).round() as i32,
        top: (center_y - radius).round() as i32,
        right: (center_x + radius).round() as i32,
        bottom: (center_y + radius).round() as i32,
    };
    round_fill(dc, bounds, highlight_color(background, strength));
}

unsafe fn draw_gear(dc: HDC, x: f32, y: f32, color: u32) -> bool {
    smooth(dc, |graphics| {
        let profile = [
            (-0.46, 7.1),
            (-0.30, 7.1),
            (-0.19, 9.2),
            (0.19, 9.2),
            (0.30, 7.1),
            (0.46, 7.1),
        ];
        let mut outline = [PointF { X: 0.0, Y: 0.0 }; 48];
        let step = std::f32::consts::FRAC_PI_4;
        for (tooth, points) in outline.chunks_exact_mut(profile.len()).enumerate() {
            for (point, (phase, radius)) in points.iter_mut().zip(profile) {
                let (sine, cosine) = ((tooth as f32 + phase) * step).sin_cos();
                *point = PointF {
                    X: x + cosine * radius,
                    Y: y + sine * radius,
                };
            }
        }
        stroke(argb(color), 1.6, |pen| {
            GdipDrawPolygon(graphics, pen, outline.as_ptr(), outline.len() as i32);
            GdipDrawEllipse(graphics, pen, x - 3.0, y - 3.0, 6.0, 6.0);
        });
    })
}
unsafe fn draw_send(dc: HDC, rect: RECT, tone: u32, disabled: bool, stop: bool) -> bool {
    smooth(dc, |g| {
        let diameter = (rect.right - rect.left).min(rect.bottom - rect.top) as f32 - 3.0;
        let x = (rect.left + rect.right) as f32 / 2.0;
        let y = (rect.top + rect.bottom) as f32 / 2.0;
        let mut brush = std::ptr::null_mut();
        let glyph_color = if theme::is_light() {
            let level = if stop { 255 } else { 240 };
            rgb(level, level, level)
        } else if stop || theme::dark_preset() {
            rgb(0, 0, 0)
        } else if disabled {
            rgb(98, 98, 98)
        } else {
            rgb(52, 52, 52)
        };
        if GdipCreateSolidFill(argb(tone), &mut brush) == 0 {
            GdipFillEllipse(
                g,
                brush,
                x - diameter / 2.0,
                y - diameter / 2.0,
                diameter,
                diameter,
            );
            GdipDeleteBrush(brush);
        }
        if stop {
            if GdipCreateSolidFill(opaque_argb(glyph_color), &mut brush) == 0 {
                GdipFillRectangle(g, brush, x - 4.5, y - 4.5, 9.0, 9.0);
                GdipDeleteBrush(brush);
            }
        } else {
            stroke(opaque_argb(glyph_color), 2.0, |pen| {
                GdipDrawLine(g, pen, x, y + 6.0, x, y - 6.0);
                let arrow = [
                    PointF {
                        X: x - 5.2,
                        Y: y - 0.8,
                    },
                    PointF { X: x, Y: y - 6.0 },
                    PointF {
                        X: x + 5.2,
                        Y: y - 0.8,
                    },
                ];
                GdipDrawLines(g, pen, arrow.as_ptr(), arrow.len() as i32);
            });
        }
    })
}

pub unsafe fn draw_prompt_copy(dc: HDC, rect: RECT, hovered: bool) {
    if hovered {
        round_fill(dc, rect, highlight_color(COMPOSER, 13));
    }
    let (x, y) = icon_center(rect);
    smooth(dc, |graphics| {
        stroke(argb(if hovered { INK } else { MUTED }), 1.25, |pen| {
            GdipDrawLine(graphics, pen, x - 6.0, y + 2.0, x - 6.0, y - 6.0);
            GdipDrawLine(graphics, pen, x - 6.0, y - 6.0, x + 2.0, y - 6.0);
            GdipDrawRectangle(graphics, pen, x - 2.5, y - 2.5, 8.0, 8.0);
        });
    });
}

pub unsafe fn draw_reply_branch(dc: HDC, rect: RECT, hovered: bool) {
    if hovered {
        round_fill(dc, rect, highlight_color(COMPOSER, 13));
    }
    let (x, y) = icon_center(rect);
    smooth(dc, |graphics| {
        stroke(argb(if hovered { INK } else { MUTED }), 1.35, |pen| {
            GdipDrawLine(graphics, pen, x - 4.0, y - 3.5, x - 4.0, y + 3.5);
            GdipDrawLine(graphics, pen, x - 4.0, y + 1.0, x + 4.0, y - 3.5);
            for (left, top) in [(x - 6.0, y - 7.5), (x - 6.0, y + 3.5), (x + 2.0, y - 7.5)] {
                GdipDrawEllipse(graphics, pen, left, top, 4.0, 4.0);
            }
        });
    });
}

unsafe fn draw_compose(dc: HDC, x: f32, y: f32, color: u32) {
    smooth(dc, |graphics| {
        stroke(argb(color), 1.35, |pen| {
            let outline = [
                PointF { X: x + 1.0, Y: y - 6.0 },
                PointF { X: x - 4.5, Y: y - 6.0 },
                PointF { X: x - 6.0, Y: y - 4.5 },
                PointF { X: x - 6.0, Y: y + 4.5 },
                PointF { X: x - 4.5, Y: y + 6.0 },
                PointF { X: x + 4.5, Y: y + 6.0 },
                PointF { X: x + 6.0, Y: y + 4.5 },
                PointF { X: x + 6.0, Y: y },
            ];
            GdipDrawLines(graphics, pen, outline.as_ptr(), outline.len() as i32);
            let pencil = [
                PointF { X: x - 1.5, Y: y + 2.0 },
                PointF { X: x - 0.8, Y: y - 0.5 },
                PointF { X: x + 5.6, Y: y - 6.9 },
                PointF { X: x + 7.4, Y: y - 5.1 },
                PointF { X: x + 1.0, Y: y + 1.3 },
                PointF { X: x - 1.5, Y: y + 2.0 },
            ];
            GdipDrawLines(graphics, pen, pencil.as_ptr(), pencil.len() as i32);
        });
    });
}

const MODEL_LEFT_PADDING: i32 = 8;
const MODEL_ARROW_LANE: i32 = 24;
pub const MODEL_CHROME_WIDTH: i32 = MODEL_LEFT_PADDING + MODEL_ARROW_LANE + 2;

unsafe fn draw_model_button(dc: HDC, rect: RECT, control: H, disabled: bool, highlight_strength: u32) {
    fill(dc, rect, COMPOSER);
    if highlight_strength > 0 {
        highlight(dc, rect, COMPOSER, highlight_strength);
    }
    let font = SelectObject(dc, SendMessageW(control, WM_GETFONT, 0, 0));
    let color = if disabled { MUTED } else { INK };
    SetTextColor(dc, theme::color(color));
    SetBkMode(dc, TRANSPARENT as i32);
    let flags = DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX;
    let label = text(control);
    let mut caption = RECT {
        left: rect.left + MODEL_LEFT_PADDING,
        right: rect.right - MODEL_ARROW_LANE,
        ..rect
    };
    if let Some((model, effort)) = label.rsplit_once("  ·  ") {
        let suffix = wide(&format!("  ·  {effort}"));
        let mut size: SIZE = zeroed();
        GetTextExtentPoint32W(dc, suffix.as_ptr(), suffix.len() as i32 - 1, &mut size);
        let mut strength = RECT {
            left: caption.left.max(caption.right - size.cx),
            ..caption
        };
        DrawTextW(dc, suffix.as_ptr(), -1, &mut strength, flags);
        caption.right = strength.left;
        if caption.right > caption.left {
            DrawTextW(dc, wide(model).as_ptr(), -1, &mut caption, flags);
        }
    } else {
        DrawTextW(dc, wide(&label).as_ptr(), -1, &mut caption, flags);
    }

    let x = (rect.right - MODEL_ARROW_LANE / 2) as f32;
    let y = (rect.top + rect.bottom) as f32 / 2.0;
    let drawn = smooth(dc, |graphics| {
        stroke(argb(color), 1.6, |pen| {
            let points = [
                PointF {
                    X: x - 3.5,
                    Y: y - 1.5,
                },
                PointF { X: x, Y: y + 2.0 },
                PointF {
                    X: x + 3.5,
                    Y: y - 1.5,
                },
            ];
            GdipDrawLines(graphics, pen, points.as_ptr(), points.len() as i32);
        });
    });
    if !drawn {
        let mut arrow = RECT {
            left: rect.right - MODEL_ARROW_LANE,
            ..rect
        };
        DrawTextW(
            dc,
            wide("▾").as_ptr(),
            -1,
            &mut arrow,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
    }
    SelectObject(dc, font);
}

unsafe fn paint_buffered(dc: HDC, rect: RECT, draw: impl Fn(HDC, RECT)) {
    let bounds = RECT {
        left: 0,
        top: 0,
        right: rect.right - rect.left,
        bottom: rect.bottom - rect.top,
    };
    let memory = CreateCompatibleDC(dc);
    if memory != 0 {
        let bitmap = CreateCompatibleBitmap(dc, bounds.right, bounds.bottom);
        if bitmap != 0 {
            let old = SelectObject(memory, bitmap);
            draw(memory, bounds);
            let painted = BitBlt(
                dc, rect.left, rect.top, bounds.right, bounds.bottom, memory, 0, 0, SRCCOPY,
            );
            SelectObject(memory, old);
            DeleteObject(bitmap);
            DeleteDC(memory);
            if painted != 0 {
                return;
            }
        } else {
            DeleteDC(memory);
        }
    }
    draw(dc, rect);
}

unsafe fn paint_turn_action(h: H, dc: HDC) {
    let mut rect: RECT = zeroed();
    GetClientRect(h, &mut rect);
    let pressed = SendMessageW(h, BM_GETSTATE, 0, 0) & BST_PUSHED as isize != 0;
    let enabled = GetWindowLongPtrW(h, GWL_STYLE) & WS_DISABLED as isize == 0;
    let stop = text(h) == "Stop";
    let tone = if enabled && (pressed || HOVERED.get().0 == h) {
        ACCENT
    } else {
        INK
    };
    paint_buffered(dc, rect, |dc, mut bounds| {
        fill(dc, bounds, COMPOSER);
        if !draw_send(dc, bounds, tone, !enabled, stop) {
            let brush = CreateSolidBrush(theme::color(tone));
            let old_brush = SelectObject(dc, brush);
            let old_pen = SelectObject(dc, GetStockObject(NULL_PEN));
            Ellipse(dc, bounds.left + 2, bounds.top + 2, bounds.right - 1, bounds.bottom - 1);
            SelectObject(dc, old_pen);
            SelectObject(dc, old_brush);
            DeleteObject(brush);
            let old = SelectObject(dc, SendMessageW(h, WM_GETFONT, 0, 0));
            SetTextColor(dc, if theme::is_light() { rgb(255, 255, 255) } else { 0 });
            SetBkMode(dc, TRANSPARENT as i32);
            DrawTextW(
                dc,
                wide(if stop { "■" } else { "↑" }).as_ptr(),
                -1,
                &mut bounds,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
            SelectObject(dc, old);
        }
    });
}

unsafe fn draw_context(dc: HDC, rect: RECT, percent: f32) {
    let size = 16.0;
    let x = (rect.left + rect.right) as f32 / 2.0 - size / 2.0;
    let y = (rect.top + rect.bottom) as f32 / 2.0 - size / 2.0;
    let ink = theme::color(INK);
    let muted = theme::color(MUTED);
    let (used, unused) = if theme::is_light() {
        (ink, rgb(169, 169, 169))
    } else {
        let dark = [0, 8, 16].into_iter().fold(0, |color, shift| {
            let channel = (muted >> shift) & 255;
            color | (((channel * 45 + 50) / 100) << shift)
        });
        let brightness: u32 = [0, 8, 16]
            .into_iter()
            .map(|shift| (ink >> shift) & 255)
            .sum();
        (
            dark,
            if brightness >= 450 {
                ink
            } else {
                rgb(169, 169, 169)
            },
        )
    };
    smooth(dc, |graphics| {
        stroke(opaque_argb(unused), 3.0, |pen| {
            GdipDrawEllipse(graphics, pen, x, y, size, size);
        });
        if percent > 0.0 {
            stroke(opaque_argb(used), 3.2, |pen| {
                GdipDrawArc(
                    graphics,
                    pen,
                    x,
                    y,
                    size,
                    size,
                    -90.0,
                    percent.min(100.0) * 3.6,
                );
            });
        }
    });
}

#[derive(Clone, Copy)]
pub enum MenuIcon {
    Glyph(&'static str),
    Open,
    App,
    Chat,
    Link,
    Folder,
    Copy,
    Document,
    Download,
    Pin,
    Reasoning,
}

unsafe fn draw_menu_icon(dc: HDC, mut rect: RECT, dpi: i32, icon: MenuIcon, flags: u32) {
    if let MenuIcon::Glyph(glyph) = icon {
        DrawTextW(dc, wide(glyph).as_ptr(), -1, &mut rect, DT_CENTER | flags);
        return;
    }
    let (x, y) = icon_center(rect);
    let scale = dpi as f32 / 96.0;
    smooth(dc, |graphics| {
        stroke(argb(MUTED), 1.4 * scale, |pen| {
            let line = |points: &[(f32, f32)]| {
                let points: Vec<PointF> = points
                    .iter()
                    .map(|&(dx, dy)| PointF {
                        X: x + (dx - 8.0) * scale,
                        Y: y + (dy - 8.0) * scale,
                    })
                    .collect();
                GdipDrawLines(graphics, pen, points.as_ptr(), points.len() as i32);
            };
            match icon {
                MenuIcon::Open => {
                    line(&[(7., 3.), (2., 3.), (2., 14.), (13., 14.), (13., 9.)]);
                    line(&[(8., 8.), (14., 2.)]);
                    line(&[(9.5, 2.), (14., 2.), (14., 6.5)]);
                }
                MenuIcon::App => {
                    line(&[(2., 3.), (14., 3.), (14., 13.), (2., 13.), (2., 3.)]);
                    line(&[(2., 6.), (14., 6.)]);
                }
                MenuIcon::Chat => {
                    line(&[
                        (3., 2.5), (13., 2.5), (14.5, 4.), (14.5, 10.), (13., 11.5),
                        (7., 11.5), (4., 14.), (4., 11.5), (3., 11.5), (1.5, 10.),
                        (1.5, 4.), (3., 2.5),
                    ]);
                    line(&[(5., 6.), (11., 6.)]);
                    line(&[(5., 8.5), (9., 8.5)]);
                }
                MenuIcon::Link => {
                    line(&[
                        (7., 5.5), (10., 2.5), (12., 2.), (14., 3.), (14.5, 5.),
                        (14., 6.5), (11., 9.5),
                    ]);
                    line(&[
                        (9., 10.5), (6., 13.5), (4., 14.), (2., 13.), (1.5, 11.),
                        (2., 9.5), (5., 6.5),
                    ]);
                    line(&[(5.5, 10.5), (10.5, 5.5)]);
                }
                MenuIcon::Folder => {
                    line(&[
                        (1.5, 13.),
                        (1.5, 3.5),
                        (6.1, 3.5),
                        (8.1, 5.8),
                        (14.5, 5.8),
                        (14.5, 13.),
                        (1.5, 13.),
                    ]);
                }
                MenuIcon::Copy => {
                    line(&[(2., 10.), (2., 2.), (10., 2.)]);
                    line(&[(5., 5.), (14., 5.), (14., 14.), (5., 14.), (5., 5.)]);
                }
                MenuIcon::Document => {
                    line(&[
                        (3., 2.),
                        (9., 2.),
                        (13., 6.),
                        (13., 14.),
                        (3., 14.),
                        (3., 2.),
                    ]);
                    line(&[(9., 2.), (9., 6.), (13., 6.)]);
                    line(&[(6., 9.), (10., 9.)]);
                    line(&[(6., 11.5), (10., 11.5)]);
                }
                MenuIcon::Download => {
                    line(&[(8., 2.), (8., 10.5)]);
                    line(&[(4.5, 7.), (8., 10.5), (11.5, 7.)]);
                    line(&[(2., 11.), (2., 14.), (14., 14.), (14., 11.)]);
                }
                MenuIcon::Pin => {
                    line(&[
                        (9., 2.),
                        (14., 7.),
                        (11.5, 7.5),
                        (9.7, 9.3),
                        (9.7, 12.),
                        (4., 6.3),
                        (6.7, 6.3),
                        (8.5, 4.5),
                        (9., 2.),
                    ]);
                    line(&[(6.85, 9.15), (2., 14.)]);
                }
                MenuIcon::Reasoning => {
                    line(&[(3., 13.), (3., 10.)]);
                    line(&[(8., 13.), (8., 7.)]);
                    line(&[(13., 13.), (13., 3.)]);
                }
                MenuIcon::Glyph(_) => {}
            }
        });
    });
}

pub unsafe fn draw_chat_menu(
    dc: HDC,
    rect: RECT,
    font: HFONT,
    dpi: i32,
    label: &str,
    symbol: MenuIcon,
    divider: bool,
    disabled: bool,
    submenu: bool,
    selected: bool,
) {
    paint_buffered(dc, rect, |dc, rect| {
        paint_menu_row(dc, rect, font, dpi, label, symbol, divider, disabled, submenu, selected);
    });
}

unsafe fn paint_menu_row(
    dc: HDC,
    rect: RECT,
    font: HFONT,
    dpi: i32,
    label: &str,
    symbol: MenuIcon,
    divider: bool,
    disabled: bool,
    submenu: bool,
    selected: bool,
) {
    let px = |value| value * dpi / 96;
    fill(dc, rect, SURFACE);
    if divider {
        let y = (rect.top + rect.bottom) / 2;
        fill(
            dc,
            RECT {
                left: rect.left + px(10),
                right: rect.right - px(10),
                top: y,
                bottom: y + 1,
            },
            EDGE,
        );
        return;
    }
    if selected && !disabled {
        round_fill(
            dc,
            RECT {
                left: rect.left + px(4),
                right: rect.right - px(4),
                top: rect.top + 1,
                bottom: rect.bottom - 1,
            },
            highlight_color(SURFACE, 11),
        );
    }
    let old_font = SelectObject(dc, font);
    SetBkMode(dc, TRANSPARENT as i32);
    SetTextColor(dc, theme::color(MUTED));
    let flags = DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX;
    let mut icon = RECT {
        left: rect.left + px(13),
        top: rect.top,
        right: rect.left + px(36),
        bottom: rect.bottom,
    };
    let checked = matches!(symbol, MenuIcon::Glyph("✓"));
    if checked {
        icon.left = rect.right - px(31);
        icon.right = rect.right - px(10);
    }
    draw_menu_icon(dc, icon, dpi, symbol, flags);
    let inset = px(if submenu || !matches!(symbol, MenuIcon::Glyph("")) { 41 } else { 14 });
    let mut caption = RECT {
        left: rect.left + inset,
        right: rect.right - inset,
        ..rect
    };
    SetTextColor(dc, theme::color(if disabled { MUTED } else { INK }));
    DrawTextW(
        dc,
        wide(label).as_ptr(),
        -1,
        &mut caption,
        DT_CENTER | DT_END_ELLIPSIS | flags,
    );
    SelectObject(dc, old_font);
}

pub fn caption_colors() -> (u32, u32, u32) {
    (theme::color(NAV), theme::color(INK), theme::color(EDGE))
}
pub fn sidebar_width(w: i32) -> i32 {
    (w / 4).clamp(218, 298)
}
const SIDEBAR_COLLAPSED_PROP: &str = "CodexLiteSidebarCollapsed";
const SIDEBAR_WIDTH_PROP: &str = "CodexLiteSidebarMotionWidth";

pub fn sidebar_collapsed(window: H) -> bool {
    unsafe { GetPropW(window, wide(SIDEBAR_COLLAPSED_PROP).as_ptr()) != 0 }
}

pub unsafe fn set_sidebar_collapsed(window: H, collapsed: bool) {
    let name = wide(SIDEBAR_COLLAPSED_PROP);
    if collapsed {
        SetPropW(window, name.as_ptr(), 1);
    } else {
        RemovePropW(window, name.as_ptr());
    }
}

pub fn chat_sidebar_width(window: H, width: i32) -> i32 {
    if let Some(current) = sidebar_motion_width(window) {
        current.min(sidebar_width(width))
    } else if sidebar_collapsed(window) {
        0
    } else {
        sidebar_width(width)
    }
}

pub fn sidebar_motion_width(window: H) -> Option<i32> {
    let value = unsafe { GetPropW(window, wide(SIDEBAR_WIDTH_PROP).as_ptr()) };
    (value != 0).then(|| value as i32 - 1)
}

pub unsafe fn set_sidebar_motion_width(window: H, width: Option<i32>) {
    let name = wide(SIDEBAR_WIDTH_PROP);
    if let Some(width) = width {
        SetPropW(window, name.as_ptr(), width as isize + 1);
    } else {
        RemovePropW(window, name.as_ptr());
    }
}

pub const BRAND_HEIGHT: i32 = 96;

pub unsafe fn brand_bounds(owner: H, sidebar: i32) -> (RECT, RECT) {
    let text_control = GetDlgItem(owner, NAV_TITLE as i32);
    let caption = wide(&text(text_control));
    let mut size: SIZE = zeroed();
    let dc = GetDC(owner);
    if dc != 0 {
        let old = SelectObject(dc, SendMessageW(text_control, WM_GETFONT, 0, 0));
        GetTextExtentPoint32W(dc, caption.as_ptr(), caption.len() as i32 - 1, &mut size);
        SelectObject(dc, old);
        ReleaseDC(owner, dc);
    }
    let caption_width = (size.cx + 3).clamp(85, sidebar - 68);
    let left = (sidebar - 48 - caption_width) / 2;
    (
        RECT {
            left,
            top: (BRAND_HEIGHT - 38) / 2,
            right: left + 38,
            bottom: (BRAND_HEIGHT + 38) / 2,
        },
        RECT {
            left: left + 48,
            top: (BRAND_HEIGHT - 34) / 2,
            right: left + 48 + caption_width,
            bottom: (BRAND_HEIGHT + 34) / 2,
        },
    )
}

unsafe fn fill_pill(dc: HDC, rect: RECT, color: u32) {
    let width = (rect.right - rect.left) as f32;
    let height = (rect.bottom - rect.top) as f32;
    if width <= 0.0 || height <= 0.0 {
        return;
    }
    let diameter = width.min(height);
    let x = rect.left as f32;
    let y = rect.top as f32 + (height - diameter) / 2.0;
    if !smooth(dc, |graphics| {
        let mut brush = std::ptr::null_mut();
        if GdipCreateSolidFill(argb(color), &mut brush) != 0 {
            return;
        }
        GdipFillEllipse(graphics, brush, x, y, diameter, diameter);
        if width > diameter {
            GdipFillRectangle(
                graphics,
                brush,
                x + diameter / 2.0,
                y,
                width - diameter,
                diameter,
            );
            GdipFillEllipse(graphics, brush, x + width - diameter, y, diameter, diameter);
        }
        GdipDeleteBrush(brush);
    }) {
        fill(dc, rect, color);
    }
}
unsafe fn brush(dc: HDC, color: u32) -> HBRUSH {
    SetDCBrushColor(dc, theme::color(color));
    GetStockObject(DC_BRUSH) as HBRUSH
}
unsafe fn fill(dc: HDC, r: RECT, color: u32) {
    FillRect(dc, &r, brush(dc, color));
}
unsafe fn card(dc: HDC, r: RECT, bg: u32, edge: u32, radius: i32) {
    let oldb = SelectObject(dc, brush(dc, bg));
    let oldp = SelectObject(dc, GetStockObject(DC_PEN));
    SetDCPenColor(dc, theme::color(edge));
    RoundRect(dc, r.left, r.top, r.right, r.bottom, radius, radius);
    SelectObject(dc, oldb);
    SelectObject(dc, oldp);
}
unsafe fn ocean(dc: HDC, area: RECT, radius: i32, glass: bool) {
    let width = area.right - area.left;
    let height = area.bottom - area.top;
    if width <= 0 || height <= 0 {
        return;
    }
    let saved = SaveDC(dc);
    let clip = CreateRoundRectRgn(
        area.left,
        area.top,
        area.right + 1,
        area.bottom + 1,
        radius,
        radius,
    );
    ExtSelectClipRgn(dc, clip, RGN_AND);
    DeleteObject(clip);
    let mut info: BITMAPINFO = zeroed();
    info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    SetStretchBltMode(dc, HALFTONE);
    SetBrushOrgEx(dc, 0, 0, std::ptr::null_mut());
    let (mode, iw, ih) = theme::placement();
    theme::pixels(glass, |pixels, sw, sh| {
        info.bmiHeader.biWidth = sw as i32;
        info.bmiHeader.biHeight = -(sh as i32);
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 24;
        let sx = width as f64 / iw as f64;
        let sy = height as f64 / ih as f64;
        let scale = if mode == 1 { sx.max(sy) } else { sx.min(sy) };
        let (dw, dh) = match mode {
            2 => (width, height),
            3 | 4 => (iw.max(1), ih.max(1)),
            _ => (
                ((iw as f64 * scale).round() as i32).max(1),
                ((ih as f64 * scale).round() as i32).max(1),
            ),
        };
        let draw = |target, x, y| {
            StretchDIBits(
                target,
                x,
                y,
                dw,
                dh,
                0,
                0,
                sw as i32,
                sh as i32,
                pixels.as_ptr().cast(),
                &info,
                DIB_RGB_COLORS,
                SRCCOPY,
            );
        };
        if mode == 4 {
            let mut visible: RECT = zeroed();
            GetClipBox(dc, &mut visible);
            if dw <= 128 && dh <= 128 {
                let tmp = CreateCompatibleDC(dc);
                let tile = CreateCompatibleBitmap(dc, dw, dh);
                if tmp != 0 && tile != 0 {
                    let prev = SelectObject(tmp, tile);
                    SetStretchBltMode(tmp, HALFTONE);
                    draw(tmp, 0, 0);
                    SelectObject(tmp, prev);
                    let pattern = CreatePatternBrush(tile);
                    if pattern != 0 {
                        SetBrushOrgEx(dc, area.left, area.top, std::ptr::null_mut());
                        FillRect(dc, &visible, pattern);
                        DeleteObject(pattern);
                        DeleteObject(tile);
                        DeleteDC(tmp);
                        return;
                    }
                }
                if tile != 0 {
                    DeleteObject(tile);
                }
                if tmp != 0 {
                    DeleteDC(tmp);
                }
            }
            let x0 = area.left + ((visible.left - area.left).max(0) / dw) * dw;
            let y0 = area.top + ((visible.top - area.top).max(0) / dh) * dh;
            for y in (y0..visible.bottom.min(area.bottom)).step_by(dh as usize) {
                for x in (x0..visible.right.min(area.right)).step_by(dw as usize) {
                    draw(dc, x, y);
                }
            }
        } else {
            draw(
                dc,
                area.left + (width - dw) / 2,
                area.top + (height - dh) / 2,
            );
        }
    });
    RestoreDC(dc, saved);
}
unsafe fn rim(dc: HDC, left: i32, right: i32, y: i32, color: u32) {
    if right > left {
        fill(
            dc,
            RECT {
                left,
                right,
                top: y,
                bottom: y + 1,
            },
            color,
        )
    }
}
unsafe fn composer_top(w: H, bottom: i32) -> i32 {
    let mut editor: RECT = zeroed();
    if GetWindowRect(GetDlgItem(w, INPUT_ID as i32), &mut editor) == 0
        || editor.bottom - editor.top < 10
    {
        return bottom - 171;
    }
    MapWindowPoints(0, w, (&mut editor as *mut RECT).cast(), 2);
    let first_chip = GetDlgItem(w, CHIP_BASE as i32);
    let mut chip: RECT = zeroed();
    if IsWindowVisible(first_chip) != 0 && GetWindowRect(first_chip, &mut chip) != 0 {
        MapWindowPoints(0, w, (&mut chip as *mut RECT).cast(), 2);
        return (chip.top - 6).min(editor.top - 7);
    }
    editor.top - 7
}
pub unsafe fn paint(w: H) {
    let mut ps: PAINTSTRUCT = zeroed();
    let dc = BeginPaint(w, &mut ps);
    let mut r: RECT = zeroed();
    GetClientRect(w, &mut r);
    fill(dc, r, CANVAS);
    let side = chat_sidebar_width(w, r.right);
    if theme::has_background() {
        ocean(dc, r, 0, false);
    } else if side > 0 {
        fill(dc, RECT { right: side, ..r }, NAV);
    }
    if side > 0 && theme::has_background() {
        let save = SaveDC(dc);
        IntersectClipRect(dc, 0, 0, side, r.bottom);
        ocean(dc, r, 0, true);
        RestoreDC(dc, save);
    }
    let icon = app_icon_at(38);
    if side > 0 && icon != 0 {
        let full_sidebar = sidebar_width(r.right);
        let (mut position, _) = brand_bounds(w, full_sidebar);
        OffsetRect(&mut position, side - full_sidebar, 0);
        DrawIconEx(
            dc,
            position.left,
            position.top,
            icon,
            position.right - position.left,
            position.bottom - position.top,
            0,
            0,
            DI_NORMAL,
        );
    }
    if IsWindowVisible(GetDlgItem(w, INPUT_ID as i32)) != 0 {
        let (x, width) = column(w, r.right);
        card(
            dc,
            RECT {
                left: x,
                top: composer_top(w, r.bottom),
                right: x + width,
                bottom: r.bottom - 40,
            },
            COMPOSER,
            COMPOSER,
            16,
        );
    }

    if side > 28 {
        rim(dc, 14, side - 14, r.bottom - 49, EDGE);
    }
    EndPaint(w, &ps);
}
pub unsafe fn install_search_style(search: H) {
    use windows_sys::Win32::UI::Shell::SetWindowSubclass;
    SetWindowSubclass(search, Some(edit_hint_proc), 134, 0);
    format_search(search);
}
pub unsafe fn install_composer_hint(composer: H) {
    use windows_sys::Win32::UI::Shell::SetWindowSubclass;
    SetWindowSubclass(composer, Some(edit_hint_proc), 135, 0);
}

unsafe fn draw_edit_hint(edit: H, dc: HDC, hint: &str) {
    if dc == 0 || GetWindowTextLengthW(edit) != 0 {
        return;
    }
    let id = GetDlgCtrlID(edit);
    if (id as usize == SIDEBAR_SEARCH || id == options::SEARCH) && GetFocus() == edit {
        return;
    }
    let mut bounds: RECT = zeroed();
    GetClientRect(edit, &mut bounds);
    let font = SelectObject(dc, SendMessageW(edit, WM_GETFONT, 0, 0));
    SetTextColor(dc, theme::color(MUTED));
    SetBkMode(dc, TRANSPARENT as i32);
    let flags = if GetDlgCtrlID(edit) as usize == INPUT_ID {
        SendMessageW(edit, EM_GETRECT, 0, (&mut bounds as *mut RECT) as isize);
        DT_LEFT | DT_TOP | DT_SINGLELINE | DT_NOPREFIX
    } else {
        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX
    };
    DrawTextW(dc, wide(hint).as_ptr(), -1, &mut bounds, flags);
    SelectObject(dc, font);
}

unsafe fn format_search(search: H) {
    let mut bounds: RECT = zeroed();
    GetClientRect(search, &mut bounds);
    if bounds.right <= 0 || bounds.bottom <= 0 {
        return;
    }
    let capsule = CreateRoundRectRgn(
        0,
        0,
        bounds.right + 1,
        bounds.bottom + 1,
        bounds.bottom,
        bounds.bottom,
    );
    if capsule != 0 && SetWindowRgn(search, capsule, 1) == 0 {
        DeleteObject(capsule);
    }
    let dc = GetDC(search);
    if dc == 0 {
        return;
    }
    let font = SelectObject(dc, SendMessageW(search, WM_GETFONT, 0, 0));
    let mut metrics: TEXTMETRICW = zeroed();
    let measured = GetTextMetricsW(dc, &mut metrics);
    SelectObject(dc, font);
    ReleaseDC(search, dc);
    if measured != 0 {
        let line = metrics.tmHeight.max(1).min(bounds.bottom);
        let top = (bounds.bottom - line) / 2;
        let margin = 12.min(bounds.right / 4);
        let format = RECT {
            left: margin,
            top,
            right: bounds.right - margin,
            bottom: top + line,
        };
        SendMessageW(search, EM_SETRECTNP, 0, (&format as *const RECT) as isize);
    }
}

unsafe fn search_paste_first_line(edit: H) -> bool {
    use windows_sys::Win32::System::{
        DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard},
        Memory::{GlobalLock, GlobalSize, GlobalUnlock},
    };
    if OpenClipboard(edit) == 0 {
        return false;
    }
    let data = GetClipboardData(13); // CF_UNICODETEXT
    let mut first = None;
    if data != 0 {
        let locked = GlobalLock(data as *mut _).cast::<u16>();
        if !locked.is_null() {
            let count = GlobalSize(data as *mut _) / 2;
            let units = std::slice::from_raw_parts(locked, count);
            let text = units.split(|c| *c == 0).next().unwrap_or_default();
            if let Some(end) = text.iter().position(|c| matches!(*c, 10 | 13)) {
                let mut line = text[..end].to_vec();
                line.push(0);
                first = Some(line);
            }
            GlobalUnlock(data as *mut _);
        }
    }
    CloseClipboard();
    if let Some(line) = first {
        SendMessageW(edit, EM_REPLACESEL, 1, line.as_ptr() as isize);
        true
    } else {
        false
    }
}

unsafe extern "system" fn edit_hint_proc(
    h: H,
    message: u32,
    w: usize,
    l: isize,
    id: usize,
    _: usize,
) -> isize {
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass};
    if message == WM_NCDESTROY {
        RemoveWindowSubclass(h, Some(edit_hint_proc), id);
        return DefSubclassProc(h, message, w, l);
    }
    let field = GetDlgCtrlID(h);
    if field as usize == INPUT_ID && message == WM_SETCURSOR && l as u16 as u32 == HTCLIENT {
        SetCursor(LoadCursorW(0, IDC_IBEAM));
        return 1;
    }
    let is_search = field as usize == SIDEBAR_SEARCH || field == options::SEARCH;
    if is_search
        && ((message == WM_CHAR && matches!(w, 10 | 13))
            || (message == WM_PASTE && search_paste_first_line(h)))
    {
        return 0;
    }
    let was_empty = matches!(
        message,
        WM_CHAR | WM_PASTE | WM_CUT | WM_CLEAR | WM_UNDO | EM_UNDO | EM_REPLACESEL | WM_SETTEXT
    )
    .then(|| GetWindowTextLengthW(h) == 0);
    let result = DefSubclassProc(h, message, w, l);
    if was_empty.is_some_and(|empty| empty != (GetWindowTextLengthW(h) == 0)) {
        InvalidateRect(h, std::ptr::null(), 1);
    }
    let hint = || {
        if field == options::SEARCH {
            "Search settings"
        } else if is_search {
            "Search chats"
        } else if antigravity::requested() {
            "Work with Antigravity"
        } else {
            "Work with Codex Lite"
        }
    };
    match message {
        WM_SIZE | WM_SETFONT if is_search => format_search(h),
        WM_SIZE | WM_SETFONT | WM_STYLECHANGED if field as usize == INPUT_ID => format_composer(h),
        WM_CHAR | WM_PASTE | WM_CUT | EM_REPLACESEL | WM_SETTEXT if field as usize == INPUT_ID => {
            let mut rect: RECT = zeroed();
            SendMessageW(h, EM_GETRECT, 0, &mut rect as *mut _ as isize);
            if rect.left != COLUMN_LEFT_PADDING {
                format_composer(h);
            }
            if message == WM_SETTEXT {
                InvalidateRect(h, std::ptr::null(), 1);
            }
        }
        WM_SETFOCUS | WM_KILLFOCUS | WM_SETTEXT => {
            InvalidateRect(h, std::ptr::null(), 1);
        }
        WM_PAINT => {
            let dc = GetDC(h);
            draw_edit_hint(h, dc, hint());
            if dc != 0 {
                ReleaseDC(h, dc);
            }
        }
        WM_PRINTCLIENT => draw_edit_hint(h, w as HDC, hint()),
        _ => {}
    }
    result
}

fn search_background(chat_search: bool) -> u32 {
    let background = theme::color(NAV);
    let darken = chat_search && theme::is_light();
    [0, 8, 16].into_iter().fold(0, |adjusted, shift| {
        let channel = (background >> shift) & 255;
        let value = if darken {
            channel.saturating_sub(6)
        } else {
            let increment = if channel > 230 { 3 } else { 11 };
            (channel + increment).min(255)
        };
        adjusted | (value << shift)
    })
}

pub unsafe fn control_color(dc: HDC, h: H) -> isize {
    let id = GetDlgCtrlID(h) as usize;
    if id == SIDEBAR_SEARCH || id as i32 == options::SEARCH {
        let bg = search_background(id == SIDEBAR_SEARCH);
        SetTextColor(dc, theme::color(NAV_INK));
        SetBkColor(dc, bg);
        SetDCBrushColor(dc, bg);
        return GetStockObject(DC_BRUSH);
    }
    let (bg, fg) = match id {
        NAV_TITLE | LIST | USAGE => (NAV, NAV_INK),
        HEADING => (CANVAS, INK),
        INPUT_ID => (COMPOSER, INK),
        WORK_LABEL => (CANVAS, MUTED),
        _ => (SURFACE, INK),
    };
    SetTextColor(dc, theme::color(fg));
    SetBkColor(dc, theme::color(bg));
    brush(dc, bg)
}
thread_local! {
    static HOVERED: std::cell::Cell<(H, isize)> = const { std::cell::Cell::new((0, -1)) };
    static SIDEBAR_HOVER_RESET: std::cell::Cell<Option<(H, i32, i32)>> = const { std::cell::Cell::new(None) };
}

pub unsafe fn install_hover(control: H) {
    use windows_sys::Win32::UI::Shell::SetWindowSubclass;
    SetWindowSubclass(control, Some(hover_proc), 136, 0);
}

unsafe fn is_row_list(control: H) -> bool {
    matches!(GetDlgCtrlID(control), id if id as usize == LIST || matches!(id, options::SEARCH_RESULTS | options::MODEL_LIST | options::EFFORT_LIST))
}

unsafe fn invalidate_hover(control: H, item: isize) {
    if control == 0 {
        return;
    }
    if GetDlgCtrlID(control) as usize == LIST {
        invalidate_sidebar_toggle(GetParent(control));
    }
    if is_row_list(control) && item >= 0 {
        let mut bounds: RECT = zeroed();
        if SendMessageW(
            control,
            LB_GETITEMRECT,
            item as usize,
            (&mut bounds as *mut RECT) as isize,
        ) != -1
        {
            InvalidateRect(control, &bounds, 0);
        }
    } else {
        InvalidateRect(control, std::ptr::null(), 0);
    }
}

unsafe fn set_hover(next: (H, isize)) {
    let old = HOVERED.replace(next);
    if old != next {
        invalidate_hover(old.0, old.1);
        invalidate_hover(next.0, next.1);
    }
}

pub unsafe fn reset_sidebar_hover(control: H) {
    let mut cursor: POINT = zeroed();
    if GetCursorPos(&mut cursor) != 0 && ScreenToClient(control, &mut cursor) != 0 {
        SIDEBAR_HOVER_RESET.set(Some((control, cursor.x, cursor.y)));
    }
    if HOVERED.get().0 == control {
        set_hover((0, -1));
    }
}

pub unsafe fn raise_sidebar_toggle(window: H) {
    let toggle = GetDlgItem(window, SIDEBAR_TOGGLE as i32);
    if toggle != 0 && GetWindow(toggle, GW_HWNDPREV) != 0 {
        SetWindowPos(
            toggle,
            HWND_TOP,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

pub unsafe fn invalidate_sidebar_toggle(window: H) {
    let toggle = GetDlgItem(window, SIDEBAR_TOGGLE as i32);
    if toggle != 0 {
        InvalidateRect(toggle, std::ptr::null(), 0);
    }
}

unsafe fn hover_at(control: H, point: isize) -> (H, isize) {
    if is_row_list(control) {
        let hit = SendMessageW(control, LB_ITEMFROMPOINT, 0, point);
        if hit >> 16 != 0 {
            return (0, -1);
        }
        (control, hit & 65535)
    } else {
        (control, 0)
    }
}

unsafe extern "system" fn hover_proc(
    h: H,
    message: u32,
    w: usize,
    l: isize,
    id: usize,
    _: usize,
) -> isize {
    use windows_sys::Win32::UI::{
        Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT},
        Shell::{DefSubclassProc, RemoveWindowSubclass},
    };
    let control = GetDlgCtrlID(h) as usize;
    if matches!(control, MODEL | TURN_ACTION) {
        match message {
            WM_ERASEBKGND => return 1,
            WM_PAINT if control == TURN_ACTION => {
                // Keep native button input and accessibility, but publish the
                // entire face once after the press or turn state has changed.
                let mut paint = zeroed();
                let dc = BeginPaint(h, &mut paint);
                if dc != 0 {
                    paint_turn_action(h, dc);
                }
                EndPaint(h, &paint);
                return 0;
            }
            WM_PRINTCLIENT if control == TURN_ACTION => {
                paint_turn_action(h, w as HDC);
                return 0;
            }
            WM_SETTEXT => {
                // The native button erases and paints immediately when its label
                // changes. Defer that paint until the updated bounds are ready.
                let result = DefWindowProcW(h, message, w, l);
                InvalidateRect(h, std::ptr::null(), 0);
                return result;
            }
            _ => {}
        }
    }
    if message == WM_NCDESTROY {
        if SIDEBAR_HOVER_RESET
            .get()
            .is_some_and(|(control, _, _)| control == h)
        {
            SIDEBAR_HOVER_RESET.set(None);
        }
        if HOVERED.get().0 == h {
            HOVERED.set((0, -1));
        }
        RemoveWindowSubclass(h, Some(hover_proc), id);
        return DefSubclassProc(h, message, w, l);
    }
    if message == WM_SETCURSOR
        && l as u16 as u32 == HTCLIENT
        && theme::client(|settings| settings.pointer_cursors)
        && GetWindowLongPtrW(h, GWL_STYLE) & WS_DISABLED as isize == 0
    {
        let on_item = if is_row_list(h) {
            let mut point: POINT = zeroed();
            GetCursorPos(&mut point) != 0
                && ScreenToClient(h, &mut point) != 0
                && hover_at(
                    h,
                    (point.x as u16 as isize) | ((point.y as u16 as isize) << 16),
                )
                .0 == h
        } else {
            true
        };
        if on_item {
            SetCursor(LoadCursorW(0, IDC_HAND));
            return 1;
        }
    }
    let result = DefSubclassProc(h, message, w, l);
    if control == TURN_ACTION
        && matches!(
            message,
            BM_SETSTATE | WM_ENABLE | WM_CAPTURECHANGED | WM_LBUTTONDOWN | WM_LBUTTONUP
                | WM_KEYDOWN | WM_KEYUP
        )
    {
        InvalidateRect(h, std::ptr::null(), 0);
    }
    match message {
        WM_MOUSEMOVE => {
            if let Some((_, x, y)) = SIDEBAR_HOVER_RESET
                .get()
                .filter(|(control, _, _)| *control == h)
            {
                let point = (l as i16 as i32, (l >> 16) as i16 as i32);
                if point == (x, y) {
                    return result;
                }
                SIDEBAR_HOVER_RESET.set(None);
            }
            let next = hover_at(h, l);
            if HOVERED.get().0 != h {
                let mut track = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: h,
                    dwHoverTime: 0,
                };
                TrackMouseEvent(&mut track);
            }
            set_hover(next);
        }
        WM_MOUSELEAVE | LB_RESETCONTENT => {
            if SIDEBAR_HOVER_RESET
                .get()
                .is_some_and(|(control, _, _)| control == h)
            {
                SIDEBAR_HOVER_RESET.set(None);
            }
            if HOVERED.get().0 == h {
                set_hover((0, -1));
            }
        }
        WM_MOUSEWHEEL | WM_VSCROLL if HOVERED.get().0 == h && is_row_list(h) => {
            let mut point: POINT = zeroed();
            if GetCursorPos(&mut point) != 0 && ScreenToClient(h, &mut point) != 0 {
                let coords = (point.x as u16 as isize) | ((point.y as u16 as isize) << 16);
                set_hover(hover_at(h, coords));
            }
        }
        _ => {}
    }
    result
}

#[cfg(test)]
#[test]
fn sidebar_hover_resets_until_the_pointer_moves() {
    unsafe {
        let button = CreateWindowExW(
            0,
            wide("BUTTON").as_ptr(),
            std::ptr::null(),
            WS_POPUP,
            0,
            0,
            64,
            32,
            0,
            0,
            GetModuleHandleW(std::ptr::null()),
            std::ptr::null(),
        );
        assert_ne!(button, 0);
        install_hover(button);
        set_hover((button, 0));
        reset_sidebar_hover(button);
        assert_ne!(HOVERED.get().0, button);
        SIDEBAR_HOVER_RESET.set(Some((button, 6, 7)));
        SendMessageW(button, WM_MOUSEMOVE, 0, (7 << 16) | 6);
        assert_ne!(HOVERED.get().0, button);
        SendMessageW(button, WM_MOUSEMOVE, 0, (7 << 16) | 8);
        assert_eq!(HOVERED.get().0, button);
        DestroyWindow(button);
    }
}

pub(super) fn highlight_color(background: u32, strength: u32) -> u32 {
    let surface = theme::color(background);
    let ink = theme::color(INK);
    [0, 8, 16].into_iter().fold(0, |color, shift| {
        let base = (surface >> shift) & 255;
        let target = (ink >> shift) & 255;
        color | (((base * (100 - strength) + target * strength + 50) / 100) << shift)
    })
}

unsafe fn round_fill(dc: HDC, bounds: RECT, color: u32) {
    let radius = (bounds.right - bounds.left)
        .min(bounds.bottom - bounds.top)
        .min(16) as f32;
    if radius <= 0.0 {
        return;
    }
    if smooth(dc, |graphics| {
        let mut path = std::ptr::null_mut();
        if GdipCreatePath(FillModeWinding, &mut path) != 0 {
            return;
        }
        let left = bounds.left as f32;
        let top = bounds.top as f32;
        let right = bounds.right as f32 - radius;
        let bottom = bounds.bottom as f32 - radius;
        for (x, y, angle) in [
            (left, top, 180.0),
            (right, top, 270.0),
            (right, bottom, 0.0),
            (left, bottom, 90.0),
        ] {
            GdipAddPathArc(path, x, y, radius, radius, angle, 90.0);
        }
        GdipClosePathFigure(path);
        let mut brush = std::ptr::null_mut();
        if GdipCreateSolidFill(opaque_argb(color), &mut brush) == 0 {
            GdipFillPath(graphics, brush, path);
            GdipDeleteBrush(brush);
        }
        GdipDeletePath(path);
    }) {
        return;
    }
    SetDCBrushColor(dc, color);
    let brush = SelectObject(dc, GetStockObject(DC_BRUSH));
    let pen = SelectObject(dc, GetStockObject(NULL_PEN));
    RoundRect(
        dc,
        bounds.left,
        bounds.top,
        bounds.right,
        bounds.bottom,
        radius as i32,
        radius as i32,
    );
    SelectObject(dc, pen);
    SelectObject(dc, brush);
}

pub(super) unsafe fn draw_code_toolbar(dc: HDC, buttons: &[(RECT, bool, bool)], dpi: i32) {
    let Some((first, ..)) = buttons.first() else {
        return;
    };
    let last = buttons.last().unwrap().0;
    let group = RECT {
        right: last.right,
        ..*first
    };
    round_fill(dc, group, highlight_color(COMPOSER, 10));
    for &(bounds, copy, hovered) in buttons {
        if hovered {
            round_fill(dc, bounds, highlight_color(COMPOSER, 22));
        }
        draw_code_button(dc, bounds, copy, dpi);
    }
    if buttons.len() == 2 {
        let x = (first.right + last.left) / 2;
        let inset = 6 * dpi / 96;
        SetDCBrushColor(dc, highlight_color(COMPOSER, 22));
        FillRect(
            dc,
            &RECT {
                left: x,
                right: x + 1,
                top: group.top + inset,
                bottom: group.bottom - inset,
            },
            GetStockObject(DC_BRUSH),
        );
    }
}

unsafe fn draw_code_button(dc: HDC, mut bounds: RECT, copy: bool, dpi: i32) {
    let scale = |px| px * dpi / 96;
    let caption = wide(if copy { "Copy" } else { "Save" });
    let mut size: SIZE = zeroed();
    GetTextExtentPoint32W(dc, caption.as_ptr(), (caption.len() - 1) as i32, &mut size);
    let content_width = scale(16) + size.cx;
    let x = bounds.left + ((bounds.right - bounds.left - content_width) / 2).max(0);
    let y = (bounds.top + bounds.bottom) / 2;
    let at = |dx, dy| POINT {
        x: x + scale(dx),
        y: y + scale(dy),
    };
    let pen = CreatePen(PS_SOLID, scale(1).max(1), theme::color(INK));
    let old_pen = SelectObject(dc, pen);
    let old_brush = SelectObject(dc, GetStockObject(NULL_BRUSH));
    if copy {
        let back = [at(0, 2), at(0, -6), at(7, -6)];
        Polyline(dc, back.as_ptr(), back.len() as i32);
        Rectangle(dc, x + scale(3), y - scale(3), x + scale(11), y + scale(6));
    } else {
        let arrow = [at(5, -6), at(5, 2)];
        let tip = [at(2, -1), arrow[1], at(8, -1)];
        let tray = [at(0, 2), at(0, 5), at(10, 5), at(10, 2)];
        for stroke in [&arrow[..], &tip, &tray] {
            Polyline(dc, stroke.as_ptr(), stroke.len() as i32);
        }
    }
    SelectObject(dc, old_brush);
    SelectObject(dc, old_pen);
    DeleteObject(pen);
    bounds.left = x + scale(16);
    SetBkMode(dc, TRANSPARENT as i32);
    SetTextColor(dc, theme::color(INK));
    DrawTextW(
        dc,
        caption.as_ptr(),
        -1,
        &mut bounds,
        DT_SINGLELINE | DT_VCENTER | DT_LEFT | DT_NOPREFIX,
    );
}

pub unsafe fn draw_settings_result(item: &DRAWITEMSTRUCT) {
    let rect = item.rcItem;
    let canvas = COMPOSER;
    fill(item.hDC, rect, canvas);
    if item.itemID == u32::MAX {
        return;
    }
    let row = item.itemID as usize;
    let length = SendMessageW(item.hwndItem, LB_GETTEXTLEN, row, 0);
    if length <= 0 {
        return;
    }
    let mut label = vec![0u16; length as usize + 1];
    SendMessageW(item.hwndItem, LB_GETTEXT, row, label.as_mut_ptr() as isize);
    let selected = item.itemState & ODS_SELECTED != 0;
    if selected || HOVERED.get() == (item.hwndItem, row as isize) {
        let fill = if selected { 16 } else { 9 };
        highlight(item.hDC, rect, canvas, fill);
    }
    let prior = SelectObject(item.hDC, SendMessageW(item.hwndItem, WM_GETFONT, 0, 0));
    let mut bounds = RECT {
        left: rect.left + 11,
        right: rect.right - 8,
        ..rect
    };
    SetTextColor(item.hDC, theme::color(INK));
    SetBkMode(item.hDC, TRANSPARENT as i32);
    DrawTextW(
        item.hDC,
        label.as_ptr(),
        -1,
        &mut bounds,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
    );
    SelectObject(item.hDC, prior);
}

pub unsafe fn draw_model_result(item: &DRAWITEMSTRUCT) {
    let rect = item.rcItem;
    let dc = item.hDC;
    fill(dc, rect, COMPOSER);
    let row = item.itemID as usize;
    if item.itemID == u32::MAX {
        return;
    }
    let length = SendMessageW(item.hwndItem, LB_GETTEXTLEN, row, 0);
    if length <= 0 {
        return;
    }
    let mut line = vec![0u16; length as usize + 1];
    SendMessageW(item.hwndItem, LB_GETTEXT, row, line.as_mut_ptr() as isize);
    let text = String::from_utf16_lossy(&line[..length as usize]);
    let (name, status) = text.split_once('\t').unwrap_or((&text, ""));
    let default = status == "Default for new chats";
    let has_detail = !status.is_empty() && !default;
    let active = item.itemState & ODS_SELECTED != 0;
    let over = HOVERED.get() == (item.hwndItem, row as isize);
    let card = RECT {
        left: rect.left + 1,
        right: rect.right - 3,
        top: rect.top + 2,
        bottom: rect.bottom - 2,
    };
    let emphasis = if default {
        4
    } else if active {
        15
    } else if over {
        11
    } else {
        5
    };
    round_fill(dc, card, highlight_color(COMPOSER, emphasis));
    let prev = SelectObject(dc, SendMessageW(item.hwndItem, WM_GETFONT, 0, 0));
    SetBkMode(dc, TRANSPARENT as i32);
    let center = (rect.top + rect.bottom) / 2;
    let left = card.left + 14;
    let right = card.right - if status.is_empty() { 12 } else { 58 };
    let mut name_rect = RECT {
        left,
        right,
        top: if !has_detail { rect.top } else { rect.top + 5 },
        bottom: if !has_detail { rect.bottom } else { center + 1 },
    };
    let flags = DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX;
    SetTextColor(dc, theme::color(if !has_detail { MUTED } else { INK }));
    DrawTextW(dc, wide(name).as_ptr(), -1, &mut name_rect, flags);
    if !status.is_empty() {
        let shown = default || status == "Shown in picker";
        if has_detail {
            let compact_status = if right - left >= 155 {
                status
            } else if shown {
                "Shown"
            } else {
                "Hidden"
            };
            let mut detail = RECT {
                left,
                right,
                top: center + 1,
                bottom: rect.bottom - 5,
            };
            SetTextColor(dc, theme::color(MUTED));
            DrawTextW(dc, wide(compact_status).as_ptr(), -1, &mut detail, flags);
        }
        let track_right = card.right - 15;
        let track = RECT {
            left: track_right - 34,
            right: track_right,
            top: center - 9,
            bottom: center + 9,
        };
        let track_color = if default {
            highlight_color(COMPOSER, 24)
        } else if shown {
            theme::color(ACCENT)
        } else {
            highlight_color(COMPOSER, 19)
        };
        round_fill(dc, track, track_color);
        let knob_left = if shown {
            track.right - 16
        } else {
            track.left + 3
        };
        let knob = RECT {
            left: knob_left,
            right: knob_left + 13,
            top: center - 6,
            bottom: center + 7,
        };
        round_fill(
            dc,
            knob,
            if default {
                theme::color(MUTED)
            } else {
                rgb(248, 249, 251)
            },
        );
    }
    SelectObject(dc, prev);
}

pub unsafe fn usage_base(dc: HDC, rect: RECT) {
    fill(dc, rect, COMPOSER);
}
pub unsafe fn usage_card(dc: HDC, rect: RECT) {
    round_fill(dc, rect, highlight_color(COMPOSER, 5));
}
pub unsafe fn usage_label(dc: HDC, mut rect: RECT, label: &str, muted: bool) {
    SetTextColor(dc, theme::color(if muted { MUTED } else { INK }));
    DrawTextW(
        dc,
        wide(label).as_ptr(),
        -1,
        &mut rect,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
    );
}
pub unsafe fn usage_meter(dc: HDC, track: RECT, percent: f64) {
    fill_pill(dc, track, EDGE);
    if percent > 0.0 {
        let right = track.left
            + ((track.right - track.left) as f64 * percent.clamp(0.0, 100.0) / 100.0).round()
                as i32;
        fill_pill(dc, RECT { right, ..track }, ACCENT);
    }
}
pub unsafe fn usage_bar(dc: HDC, rect: RECT) {
    if rect.right > rect.left {
        fill(dc, rect, ACCENT);
    }
}
pub unsafe fn usage_axis(dc: HDC, rect: RECT) {
    for y in [rect.bottom - 1, (rect.top + rect.bottom) / 2, rect.top] {
        fill(
            dc,
            RECT {
                top: y,
                bottom: y + 1,
                ..rect
            },
            EDGE,
        );
    }
}

unsafe fn highlight(dc: HDC, rect: RECT, background: u32, strength: u32) {
    let mut padded = rect;
    InflateRect(&mut padded, -2, -2);
    round_fill(dc, padded, highlight_color(background, strength));
}

unsafe fn draw_sidebar_highlights_behind_toggle(dc: HDC, toggle: H, bounds: RECT) {
    let list = GetDlgItem(GetParent(toggle), LIST as i32);
    if IsWindowVisible(list) == 0 {
        return;
    }
    let selected = SendMessageW(list, LB_GETCURSEL, 0, 0);
    let hover = HOVERED.get();
    let saved = SaveDC(dc);
    let mut client: RECT = zeroed();
    GetClientRect(list, &mut client);
    MapWindowPoints(list, toggle, (&mut client as *mut RECT).cast(), 2);
    IntersectClipRect(dc, client.left, client.top, client.right, client.bottom);
    IntersectClipRect(dc, bounds.left, bounds.top, bounds.right, bounds.bottom);
    for (row, strength) in [
        (selected, 17),
        (if hover.0 == list { hover.1 } else { -1 }, 10),
    ] {
        if row < 0 || order::is_group(order::item(list, row)) || (strength == 10 && row == selected)
        {
            continue;
        }
        let mut rectangle: RECT = zeroed();
        if SendMessageW(
            list,
            LB_GETITEMRECT,
            row as usize,
            &mut rectangle as *mut _ as isize,
        ) != -1
        {
            MapWindowPoints(list, toggle, (&mut rectangle as *mut RECT).cast(), 2);
            highlight(dc, rectangle, NAV, strength);
        }
    }
    RestoreDC(dc, saved);
}

pub unsafe fn measure(b: isize) -> isize {
    let item = &mut *(b as *mut MEASUREITEMSTRUCT);
    if item.CtlType == ODT_COMBOBOX {
        item.itemHeight = 23;
        return 1;
    }
    if item.CtlID == LIST as u32 {
        item.itemHeight = 39;
        return 1;
    }
    0
}
pub unsafe fn draw(b: isize) -> isize {
    let item = &*(b as *const DRAWITEMSTRUCT);
    let id = item.CtlID as usize;
    let dc = item.hDC;
    let rect = item.rcItem;
    let selected = item.itemState & ODS_SELECTED != 0;
    let disabled = item.itemState & ODS_DISABLED != 0;
    let hovered = !disabled
        && HOVERED.get()
            == (
                item.hwndItem,
                if id == LIST { item.itemID as isize } else { 0 },
            );
    let label;
    let mut bounds = rect;
    let flags;
    if id == SIDEBAR_TOGGLE {
        let collapsed = sidebar_collapsed(GetParent(item.hwndItem));
        backdrop(dc, rect, item.hwndItem, !collapsed);
        if hovered || selected {
            round_fill(
                dc,
                rect,
                highlight_color(if collapsed { CANVAS } else { NAV }, 14),
            );
        } else if !collapsed {
            draw_sidebar_highlights_behind_toggle(dc, item.hwndItem, rect);
        }
        let (x, y) = icon_center(rect);
        smooth(dc, |graphics| {
            stroke(argb(INK), 1.55, |pen| {
                let direction = if collapsed { 1.0 } else { -1.0 };
                let tip = x + 2.5 * direction;
                let flank = x - 2.5 * direction;
                let half_height = 7.0;
                GdipDrawLine(graphics, pen, flank, y - half_height, tip, y);
                GdipDrawLine(graphics, pen, tip, y, flank, y + half_height);
            });
        });
        return 1;
    }
    if id == JUMP_LATEST || (CHIP_BASE..CHIP_BASE + CHIP_LIMIT).contains(&id) {
        if let Some(image) = images::chip(item.hwndItem) {
            fill(dc, rect, COMPOSER);
            round_fill(
                dc,
                rect,
                highlight_color(COMPOSER, if hovered { 14 } else { 8 }),
            );
            image.draw(
                dc,
                RECT {
                    left: rect.left + images::COMPOSER_X_PAD,
                    right: rect.right - images::COMPOSER_REMOVE_WIDTH,
                    top: rect.top + images::COMPOSER_Y_PAD,
                    bottom: rect.bottom - images::COMPOSER_Y_PAD,
                },
            );
            let previous = SelectObject(dc, SendMessageW(item.hwndItem, WM_GETFONT, 0, 0));
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, theme::color(if hovered { INK } else { MUTED }));
            let mut remove = RECT {
                left: rect.right - images::COMPOSER_REMOVE_WIDTH,
                ..rect
            };
            DrawTextW(
                dc,
                wide("×").as_ptr(),
                -1,
                &mut remove,
                DT_CENTER | DT_SINGLELINE | DT_VCENTER,
            );
            SelectObject(dc, previous);
        } else {
            settings_button(item, None, SettingsButton::Action);
        }
        return 1;
    }
    if id == CONTEXT {
        fill(dc, rect, COMPOSER);
        draw_context(dc, rect, text(item.hwndItem).parse().unwrap_or_default());
        return 1;
    }
    if matches!(
        id,
        NAV_TITLE | HEADING | STATUS | WORK_LABEL | USAGE
    ) {
        let side = matches!(id, NAV_TITLE | WORK_LABEL | USAGE);
        backdrop(dc, rect, item.hwndItem, side);
        if id == WORK_LABEL {
            bounds.left += 8;
            bounds.right -= 8;
            if hovered || selected {
                highlight(dc, rect, NAV, if selected { 16 } else { 10 });
            }
        }
        let mut value = text(item.hwndItem);
        if id == STATUS {
            if let Some((progress, feedback)) = value.split_once('\t') {
                let old = SelectObject(dc, SendMessageW(item.hwndItem, WM_GETFONT, 0, 0));
                let sample = wide("Compacting...");
                let mut progress_size: SIZE = zeroed();
                GetTextExtentPoint32W(dc, sample.as_ptr(), sample.len() as i32 - 1, &mut progress_size);
                let feedback_left = (bounds.left + progress_size.cx + popup::px(item.hwndItem, 17)).min(bounds.right);
                let mut feedback_rect = RECT { left: feedback_left, ..bounds };
                SetTextColor(dc, theme::color(MUTED));
                SetBkMode(dc, TRANSPARENT as i32);
                DrawTextW(dc, wide(feedback).as_ptr(), -1, &mut feedback_rect,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);
                SelectObject(dc, old);
                bounds.right = feedback_left - popup::px(item.hwndItem, 8);
                value = progress.to_owned();
            }
        }
        if id == HEADING && (hovered || selected) {
            let caption = wide(&format!("{value}  ▾"));
            let old = SelectObject(dc, SendMessageW(item.hwndItem, WM_GETFONT, 0, 0));
            let mut size: SIZE = zeroed();
            GetTextExtentPoint32W(dc, caption.as_ptr(), caption.len() as i32 - 1, &mut size);
            SelectObject(dc, old);
            round_fill(
                dc,
                RECT {
                    right: (rect.left + size.cx + 24).min(rect.right),
                    ..rect
                },
                highlight_color(CANVAS, if selected { 16 } else { 10 }),
            );
        }
        if id == HEADING {
            bounds.left += COLUMN_LEFT_PADDING;
            bounds.right -= 12;
            // The title hit area extends four pixels below the original label.
            bounds.bottom -= 4;
        }
        if id == USAGE {
            let fraction = value
                .split_once('%')
                .and_then(|(n, _)| n.parse::<i32>().ok());
            let mut track = rect;
            track.left += 2;
            label = wide(&fraction.map_or_else(
                || "—".to_owned(),
                |_| value.replace(" weekly remaining", ""),
            ));
            let font = SelectObject(dc, SendMessageW(item.hwndItem, WM_GETFONT, 0, 0));
            let mut extent: SIZE = zeroed();
            GetTextExtentPoint32W(dc, label.as_ptr(), label.len() as i32 - 1, &mut extent);
            SelectObject(dc, font);
            track.right = (rect.right - extent.cx - 11).max(track.left + 12);
            track.top = (rect.top + rect.bottom) / 2 - 3;
            track.bottom = track.top + 6;
            fill_pill(dc, track, EDGE);
            if let Some(percent) = fraction {
                fill_pill(
                    dc,
                    RECT {
                        right: track.left + (track.right - track.left) * percent / 100,
                        ..track
                    },
                    ACCENT,
                );
            }
            bounds.left = track.right + 9;
            bounds.right -= 2;
        } else {
            label = if id == HEADING {
                wide(&format!("{value}  ▾"))
            } else {
                wide(&value)
            };
        }
        SetTextColor(
            dc,
            theme::color(
                if id == STATUS || (id == WORK_LABEL && !hovered && !selected)
                {
                    MUTED
                } else {
                    INK
                },
            ),
        );
        flags = if id == USAGE {
            DT_RIGHT
        } else {
            DT_LEFT
        };
    } else if id == PLUS {
        fill(dc, rect, COMPOSER);
        if selected || hovered {
            icon_highlight(dc, rect, COMPOSER, if selected { 16 } else { 10 });
        }
        let (x, y) = icon_center(rect);
        if smooth(dc, |graphics| {
            stroke(argb(if disabled { MUTED } else { INK }), 2.2, |pen| {
                GdipDrawLine(graphics, pen, x - 7.5, y, x + 7.5, y);
                GdipDrawLine(graphics, pen, x, y - 7.5, x, y + 7.5);
            });
        }) {
            return 1;
        }
        label = wide("+");
        SetTextColor(dc, theme::color(INK));
        flags = DT_CENTER;
    } else if id == MODEL {
        let strength = if selected {
            16
        } else if hovered {
            10
        } else {
            0
        };
        paint_buffered(dc, rect, |dc, rect| {
            draw_model_button(dc, rect, item.hwndItem, disabled, strength);
        });
        return 1;
    } else if id == TURN_ACTION {
        // Native press and focus notifications can request synchronous owner
        // drawing. The button paints its complete face in WM_PAINT instead.
        return 1;
    } else if id == LIST {
        backdrop(dc, rect, item.hwndItem, true);
        if item.itemID == u32::MAX {
            return 1;
        }
        let length = SendMessageW(item.hwndItem, LB_GETTEXTLEN, item.itemID as usize, 0);
        if length < 0 {
            return 1;
        }
        let mut buf = vec![0; length as usize + 1];
        SendMessageW(
            item.hwndItem,
            LB_GETTEXT,
            item.itemID as usize,
            buf.as_mut_ptr() as isize,
        );
        let (row, activity) = order::row_data(item.hwndItem, item.itemID as isize);
        let group = order::is_group(row);
        let dark_mode = theme::is_dark_mode();
        label = buf;
        if (selected && !group) || hovered {
            highlight(dc, rect, NAV, if selected && !group { 17 } else { 10 });
        }
        SetTextColor(dc, theme::color(NAV_INK));
        if group {
            bounds.left += 8;
            let group_ink = if matches!(row, order::PINNED | order::OTHER) {
                if theme::is_light() {
                    rgb(82, 82, 82)
                } else if dark_mode {
                    rgb(133, 133, 133)
                } else {
                    rgb(172, 172, 172)
                }
            } else {
                theme::color(ACCENT)
            };
            SetTextColor(dc, group_ink);
        } else {
            let mid = (rect.top + rect.bottom) / 2;
            bounds.left += 33;
            let color = match activity {
                order::Activity::Idle => None,
                order::Activity::Working => Some(rgb(69, 179, 104)),
                order::Activity::Complete => Some(rgb(79, 148, 242)),
            };
            if let Some(color) = color {
                let scale = |n| popup::px(item.hwndItem, n);
                let size = scale(if dark_mode { 9 } else { 7 });
                let x = bounds.left;
                bounds.left += size + scale(6);
                let top = mid - size / 2;
                let old_brush = SelectObject(dc, GetStockObject(DC_BRUSH));
                let old_pen = SelectObject(dc, GetStockObject(NULL_PEN));
                let old_color = SetDCBrushColor(dc, color);
                Ellipse(dc, x, top, x + size, top + size);
                SetDCBrushColor(dc, old_color);
                SelectObject(dc, old_pen);
                SelectObject(dc, old_brush);
            }
        }
        bounds.right -= 7;
        if let Some(split) = label.iter().position(|&unit| unit == b'\n' as u16) {
            let old = SelectObject(dc, SendMessageW(item.hwndItem, WM_GETFONT, 0, 0));
            SetBkMode(dc, TRANSPARENT as i32);
            let middle = (bounds.top + bounds.bottom) / 2;
            let style = DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX;
            DrawTextW(dc, label.as_ptr(), split as i32, &mut RECT { bottom: middle, ..bounds }, style);
            SetTextColor(dc, highlight_color(NAV, 68));
            DrawTextW(dc, label[split + 1..].as_ptr(), -1, &mut RECT { top: middle, ..bounds }, style);
            SelectObject(dc, old);
            return 1;
        }
        flags = DT_LEFT;
    } else if id == SIDEBAR_NEW_CHAT {
        backdrop(dc, rect, item.hwndItem, true);
        if !disabled && (selected || hovered || item.itemState & ODS_FOCUS != 0) {
            highlight(dc, rect, NAV, if selected { 17 } else { 10 });
        }
        let ink = if disabled { MUTED } else { NAV_INK };
        draw_compose(
            dc,
            (rect.left + 17) as f32,
            (rect.top + rect.bottom) as f32 / 2.0,
            ink,
        );
        bounds.left += 33;
        label = wide(&text(item.hwndItem));
        SetTextColor(dc, theme::color(ink));
        flags = DT_LEFT;
    } else {
        let sidebar = matches!(id, OPTIONS | MORE) && !sidebar_collapsed(GetParent(item.hwndItem));
        let active = GetWindowLongPtrW(item.hwndItem, GWLP_USERDATA) == 1;
        let outer = if sidebar { NAV } else { CANVAS };
        if matches!(id, OPTIONS | MORE) {
            backdrop(dc, rect, item.hwndItem, sidebar)
        } else {
            fill(dc, rect, outer)
        }
        let (bg, fg, edge) = if disabled && sidebar {
            (NAV, rgb(155, 176, 180), rgb(51, 75, 83))
        } else if disabled {
            (CANVAS, rgb(123, 138, 142), EDGE)
        } else if active {
            (rgb(18, 70, 83), rgb(160, 251, 241), rgb(54, 139, 151))
        } else if sidebar {
            (rgb(11, 45, 64), NAV_INK, rgb(38, 92, 111))
        } else {
            (SURFACE, INK, EDGE)
        };
        if id == OPTIONS {
            if selected || hovered {
                icon_highlight(dc, rect, outer, if selected { 16 } else { 10 });
            }
        } else {
            card(
                dc,
                rect,
                if selected { rgb(26, 94, 111) } else { bg },
                edge,
                10,
            );
        }
        if id == OPTIONS {
            let (x, y) = icon_center(rect);
            if draw_gear(dc, x, y, fg) {
                return 1;
            }
        }
        label = wide(&text(item.hwndItem));
        SetTextColor(dc, theme::color(if selected { NAV_INK } else { fg }));
        flags = DT_CENTER;
    }
    let old = SelectObject(dc, SendMessageW(item.hwndItem, WM_GETFONT, 0, 0));
    SetBkMode(dc, TRANSPARENT as i32);
    DrawTextW(
        dc,
        label.as_ptr(),
        -1,
        &mut bounds,
        flags | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
    );
    SelectObject(dc, old);
    1
}

pub unsafe fn options_color(dc: HDC) -> isize {
    SetTextColor(dc, theme::color(INK));
    SetBkColor(dc, theme::color(COMPOSER));
    brush(dc, COMPOSER)
}

pub unsafe fn draw_popup_list_row(item: &DRAWITEMSTRUCT) {
    let dc = item.hDC;
    let mut bounds = item.rcItem;
    fill(dc, bounds, COMPOSER);
    if item.itemID == u32::MAX {
        return;
    }
    if item.itemState & (ODS_SELECTED | ODS_FOCUS) != 0 {
        round_fill(dc, bounds, highlight_color(COMPOSER, 12));
    }
    let index = item.itemID as usize;
    let length = SendMessageW(item.hwndItem, LB_GETTEXTLEN, index, 0);
    if length <= 0 {
        return;
    }
    let mut label = vec![0u16; length as usize + 1];
    SendMessageW(item.hwndItem, LB_GETTEXT, index, label.as_mut_ptr() as isize);
    let font = SendMessageW(item.hwndItem, WM_GETFONT, 0, 0);
    let previous = SelectObject(dc, font);
    SetBkMode(dc, TRANSPARENT as i32);
    SetTextColor(dc, theme::color(INK));
    bounds.left += 6;
    bounds.right -= 6;
    DrawTextW(dc, label.as_ptr(), -1, &mut bounds,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);
    SelectObject(dc, previous);
}

pub unsafe fn settings_slider(window: H, dc: HDC) {
    let mut area: RECT = zeroed();
    GetClientRect(window, &mut area);
    fill(dc, area, COMPOSER);
    let mut track: RECT = zeroed();
    let mut thumb: RECT = zeroed();
    SendMessageW(window, TBM_GETCHANNELRECT, 0, (&mut track as *mut RECT) as isize);
    SendMessageW(window, TBM_GETTHUMBRECT, 0, (&mut thumb as *mut RECT) as isize);
    let midpoint = (track.top + track.bottom) / 2;
    track.top = midpoint - 2;
    track.bottom = midpoint + 2;
    fill(dc, track, EDGE);
    let enabled = GetWindowLongPtrW(window, GWL_STYLE) & WS_DISABLED as isize == 0;
    if enabled {
        let position = ((thumb.left + thumb.right) / 2).clamp(track.left, track.right.max(track.left));
        fill(dc, RECT { right: position, ..track }, ACCENT);
    }
    thumb.top = midpoint - 6;
    thumb.bottom = midpoint + 6;
    fill(dc, thumb, if enabled { INK } else { MUTED });
}

pub unsafe fn popup_chrome(window: H) {
    use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
    crate::popup::round_window(window);
    let dark = (!theme::is_light()) as i32;
    if DwmSetWindowAttribute(window, 20, (&dark as *const i32).cast(), 4) < 0 {
        DwmSetWindowAttribute(window, 19, (&dark as *const i32).cast(), 4);
    }
    for (attribute, value) in [(34, EDGE), (35, COMPOSER), (36, INK)] {
        let color = theme::color(value);
        DwmSetWindowAttribute(window, attribute, (&color as *const u32).cast(), 4);
    }
}

pub unsafe fn refresh_popup(window: H) {
    if theme::refresh_system_theme() {
        let owner = GetAncestor(window, GA_ROOTOWNER);
        if owner != 0 && owner != window {
            PostMessageW(owner, POPUP_PALETTE_CHANGED, 0, 0);
        }
    }
    popup_chrome(window);
    RedrawWindow(window, std::ptr::null(), 0, RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN);
}

pub unsafe fn draw_question_option(
    item: &DRAWITEMSTRUCT,
    row: Option<&(String, String)>,
    hovered: bool,
) {
    let dc = item.hDC;
    let rect = item.rcItem;
    fill(dc, rect, COMPOSER);
    let Some((name, detail)) = row else {
        return;
    };
    let chosen = item.itemState & ODS_SELECTED != 0;
    let focused = item.itemState & ODS_FOCUS != 0;
    if chosen || focused || hovered {
        let background = RECT {
            left: rect.left + 2,
            right: rect.right - 2,
            top: rect.top + 1,
            bottom: rect.bottom - 1,
        };
        round_fill(
            dc,
            background,
            highlight_color(COMPOSER, if chosen { 17 } else { 9 }),
        );
        if chosen {
            round_fill(
                dc,
                RECT {
                    left: rect.left + 4,
                    right: rect.left + 7,
                    top: rect.top + 7,
                    bottom: rect.bottom - 7,
                },
                theme::color(ACCENT),
            );
        }
    }
    let previous = SelectObject(dc, SendMessageW(item.hwndItem, WM_GETFONT, 0, 0));
    SetBkMode(dc, TRANSPARENT as i32);
    SetTextColor(dc, theme::color(if chosen { ACCENT } else { MUTED }));
    let mut shortcut = RECT {
        left: rect.left + 11,
        right: rect.left + 32,
        top: rect.top + question_panel::ROW_PAD,
        ..rect
    };
    let number = if item.itemID < 9 {
        (item.itemID + 1).to_string()
    } else {
        String::new()
    };
    DrawTextW(
        dc,
        wide(&number).as_ptr(),
        -1,
        &mut shortcut,
        DT_CENTER | DT_SINGLELINE | DT_NOPREFIX,
    );
    let flags = DT_CENTER | DT_WORDBREAK | DT_EDITCONTROL | DT_NOPREFIX;
    let mut label = RECT {
        left: rect.left + 34,
        right: rect.right - 34,
        top: rect.top + question_panel::ROW_PAD,
        bottom: rect.bottom - 5,
    };
    SetTextColor(dc, theme::color(INK));
    let height = DrawTextW(dc, wide(name).as_ptr(), -1, &mut label, flags);
    if !detail.is_empty() {
        label.top += height + 4;
        SetTextColor(dc, theme::color(MUTED));
        DrawTextW(dc, wide(detail).as_ptr(), -1, &mut label, flags);
    }
    SelectObject(dc, previous);
}
pub unsafe fn settings_label(dc: HDC, sidebar: bool, muted: bool) -> isize {
    let background = if sidebar { NAV } else { COMPOSER };
    SetTextColor(dc, theme::color(if muted { MUTED } else { INK }));
    SetBkColor(dc, theme::color(background));
    brush(dc, background)
}
#[derive(Clone, Copy)]
pub enum SettingsButton {
    Navigation { active: bool },
    Back,
    Action,
    Dropdown,
    PopupDropdown,
    Folder,
    Primary,
    Apply { saved: bool },
}

pub unsafe fn settings_background(dc: HDC, rect: RECT, rail: i32, heading: i32, footer: i32) {
    fill(dc, rect, COMPOSER);
    fill(
        dc,
        RECT {
            right: rail,
            ..rect
        },
        NAV,
    );
    fill(
        dc,
        RECT {
            left: rail,
            right: rail + 1,
            ..rect
        },
        EDGE,
    );
    fill(
        dc,
        RECT {
            left: rail + 20,
            top: footer,
            right: rect.right - 24,
            bottom: footer + 1,
        },
        EDGE,
    );
    if heading > 0 {
        fill(
            dc,
            RECT {
                left: rail + 20,
                top: heading,
                right: rect.right - 24,
                bottom: heading + 1,
            },
            EDGE,
        );
    }
}

pub unsafe fn settings_button(item: &DRAWITEMSTRUCT, chip: Option<u32>, kind: SettingsButton) {
    if matches!(
        kind,
        SettingsButton::Action | SettingsButton::Primary | SettingsButton::Dropdown
            | SettingsButton::PopupDropdown
    ) {
        paint_buffered(item.hDC, item.rcItem, |dc, rect| {
            paint_settings_button(&DRAWITEMSTRUCT { hDC: dc, rcItem: rect, ..*item }, chip, kind);
        });
    } else {
        paint_settings_button(item, chip, kind);
    }
}

#[cfg(test)]
#[test]
fn sign_in_buttons_keep_rounded_theme_colors() {
    unsafe {
        let screen = GetDC(0);
        let dc = CreateCompatibleDC(screen);
        let bitmap = CreateCompatibleBitmap(screen, 120, 36);
        assert_ne!(bitmap, 0);
        let old = SelectObject(dc, bitmap);
        let button = CreateWindowExW(
            0, wide("BUTTON").as_ptr(), wide("").as_ptr(), WS_POPUP,
            0, 0, 120, 36, 0, 0, GetModuleHandleW(std::ptr::null()), std::ptr::null(),
        );
        assert_ne!(button, 0);

        let previous = theme::current();
        for preset in 0..3 {
            let mut settings = previous.clone();
            settings.apply_preset(preset);
            theme::test_palette(settings);

            for (kind, state, expected) in [
                (SettingsButton::Primary, 0, theme::color(INK)),
                (SettingsButton::Primary, ODS_DISABLED, highlight_color(COMPOSER, 4)),
                (SettingsButton::Action, 0, highlight_color(COMPOSER, 7)),
            ] {
                let item = DRAWITEMSTRUCT {
                    hDC: dc,
                    hwndItem: button,
                    itemState: state,
                    rcItem: RECT { left: 0, top: 0, right: 120, bottom: 36 },
                    ..zeroed()
                };
                settings_button(&item, None, kind);
                assert_eq!(GetPixel(dc, 60, 18), expected);
                for (x, y) in [(0, 0), (119, 0), (0, 35), (119, 35)] {
                    assert_eq!(GetPixel(dc, x, y), theme::color(COMPOSER));
                }
            }
        }
        theme::test_palette(previous);
        DestroyWindow(button);
        SelectObject(dc, old);
        DeleteObject(bitmap);
        DeleteDC(dc);
        ReleaseDC(0, screen);
    }
}

unsafe fn paint_settings_button(item: &DRAWITEMSTRUCT, chip: Option<u32>, kind: SettingsButton) {
    let dc = item.hDC;
    let rect = item.rcItem;
    let pressed = item.itemState & ODS_SELECTED != 0;
    let focused = item.itemState & (ODS_FOCUS | ODS_NOFOCUSRECT) == ODS_FOCUS;
    let hovered = HOVERED.get().0 == item.hwndItem;
    let disabled = item.itemState & ODS_DISABLED != 0;
    let navigation = matches!(
        kind,
        SettingsButton::Navigation { .. } | SettingsButton::Back
    );
    let active = matches!(kind, SettingsButton::Navigation { active: true });
    let primary = matches!(kind, SettingsButton::Primary) && !disabled;
    let background = if navigation { NAV } else { COMPOSER };
    fill(dc, rect, background);
    let strength = if disabled {
        4
    } else if pressed || active {
        16
    } else if focused || hovered {
        12
    } else {
        7
    };
    if !navigation || active || pressed || hovered || focused {
        let color = if let SettingsButton::Apply { saved } = kind {
            if saved {
                rgb(49, 52, 58)
            } else if hovered || pressed {
                rgb(212, 216, 222)
            } else {
                rgb(229, 232, 237)
            }
        } else if primary {
            if pressed || focused || hovered {
                let ink = theme::color(INK);
                let surface = theme::color(background);
                [0, 8, 16].into_iter().fold(0, |color, shift| {
                    let base = (ink >> shift) & 255;
                    let target = (surface >> shift) & 255;
                    color | (((base * 89 + target * 11 + 50) / 100) << shift)
                })
            } else {
                theme::color(INK)
            }
        } else {
            highlight_color(background, strength)
        };
        let interior = if navigation {
            RECT {
                top: rect.top + 1,
                bottom: rect.bottom - 1,
                ..rect
            }
        } else {
            rect
        };
        round_fill(dc, interior, color);
        if navigation && active {
            let rail = RECT {
                left: rect.left + 3,
                right: rect.left + 6,
                top: rect.top + 7,
                bottom: rect.bottom - 7,
            };
            round_fill(dc, rail, theme::color(ACCENT));
        }
    }
    let swatch_end = chip.map(|color| {
        let center = (rect.top + rect.bottom) / 2;
        let swatch = RECT {
            left: rect.left + 10,
            right: rect.left + 24,
            top: center - 6,
            bottom: center + 6,
        };
        round_fill(dc, swatch, color);
        swatch.right
    });

    let old_font = SelectObject(dc, SendMessageW(item.hwndItem, WM_GETFONT, 0, 0));
    let foreground = if disabled {
        MUTED
    } else if primary {
        background
    } else {
        INK
    };
    SetTextColor(
        dc,
        match kind {
            SettingsButton::Apply { saved: true } => rgb(226, 230, 236),
            SettingsButton::Apply { saved: false } => rgb(29, 34, 41),
            _ => theme::color(foreground),
        },
    );
    SetBkMode(dc, TRANSPARENT as i32);
    let mut label = rect;
    if matches!(kind, SettingsButton::PopupDropdown) {
        label.left += 27;
        label.right -= 27;
    } else if matches!(kind, SettingsButton::Back | SettingsButton::Action | SettingsButton::Primary) {
        label.left += 8;
        label.right -= 8;
    } else {
        label.left += 12;
        label.right -= if matches!(kind, SettingsButton::Dropdown | SettingsButton::Folder) {
            27
        } else {
            10
        };
    }
    if let Some(end) = swatch_end {
        label.left = end + 8;
    }
    let alignment = match kind {
        SettingsButton::Navigation { .. } | SettingsButton::Dropdown | SettingsButton::Folder => {
            DT_LEFT
        }
        _ if swatch_end.is_some() => DT_LEFT,
        _ => DT_CENTER,
    };
    let ellipsis = if matches!(kind, SettingsButton::Folder) {
        DT_PATH_ELLIPSIS
    } else {
        DT_END_ELLIPSIS
    };
    DrawTextW(
        dc,
        wide(&text(item.hwndItem)).as_ptr(),
        -1,
        &mut label,
        alignment | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | ellipsis,
    );
    SelectObject(dc, old_font);
    let x = (rect.right - 14) as f32;
    let y = ((rect.top + rect.bottom) / 2) as f32;
    if matches!(kind, SettingsButton::Dropdown | SettingsButton::PopupDropdown | SettingsButton::Folder) {
        smooth(dc, |graphics| {
            stroke(argb(MUTED), 1.45, |pen| {
                if matches!(kind, SettingsButton::Dropdown | SettingsButton::PopupDropdown) {
                    GdipDrawLine(graphics, pen, x - 3.0, y - 1.5, x, y + 1.5);
                    GdipDrawLine(graphics, pen, x, y + 1.5, x + 3.0, y - 1.5);
                } else {
                    GdipDrawLine(graphics, pen, x - 1.5, y - 3.0, x + 1.5, y);
                    GdipDrawLine(graphics, pen, x + 1.5, y, x - 1.5, y + 3.0);
                }
            });
        });
    }
}

unsafe fn backdrop(dc: HDC, rect: RECT, h: H, sidebar: bool) {
    let saved = SaveDC(dc);
    IntersectClipRect(dc, rect.left, rect.top, rect.right, rect.bottom);
    fill(
        dc,
        rect,
        if sidebar && !theme::has_background() {
            NAV
        } else {
            CANVAS
        },
    );
    if theme::has_background() {
        ocean(dc, app_wallpaper_area(h), 0, sidebar);
    }
    RestoreDC(dc, saved);
}
pub unsafe fn draw_frost(dc: HDC, h: H, rect: RECT) {
    fill(dc, rect, SURFACE);
    ocean(dc, app_wallpaper_area(h), 0, true);
}
pub unsafe fn draw_chat_background(dc: HDC, h: H, rect: RECT) {
    fill(dc, rect, CANVAS);
    if theme::has_background() {
        ocean(dc, app_wallpaper_area(h), 0, false);
    }
}
/// One centered column for the reader and composer.
pub fn column(w: H, window_width: i32) -> (i32, i32) {
    let side = chat_sidebar_width(w, window_width);
    let available = (window_width - side).max(1);
    let dpi = unsafe { windows_sys::Win32::UI::HiDpi::GetDpiForWindow(w) }.max(96) as i32;
    let baseline = (available - 50).max(1).min(936 * dpi / 96);
    let width = (baseline * 9 + 5) / 10;
    (side + (available - width) / 2, width)
}
pub unsafe fn reading_column(h: H, offset: i32, column_width: i32) {
    let mut r: RECT = zeroed();
    GetClientRect(h, &mut r);
    if r.right < 36 || r.bottom < 6 {
        return;
    }
    r.left = offset + COLUMN_LEFT_PADDING;
    r.right = r.right.min(offset + column_width - 20);
    if GetDlgCtrlID(h) as usize == INPUT_ID {
        r.top += 6;
        r.bottom -= 2;
    } else {
        r.top += 2;
        r.bottom -= 16;
    }
    let message = if sidebar_motion_width(GetAncestor(h, GA_ROOT)).is_some() {
        EM_SETRECTNP
    } else {
        EM_SETRECT
    };
    SendMessageW(h, message, 0, &r as *const _ as isize);
}

pub unsafe fn format_composer(edit: H) {
    let mut outer: RECT = zeroed();
    if GetWindowRect(edit, &mut outer) != 0 {
        reading_column(edit, 0, outer.right - outer.left);
    }
}

// Express the fixed wallpaper in either the document or the neighboring overlay's
// client coordinates so the scrollbar gutter is seamless when the thumb vanishes.
unsafe fn app_wallpaper_area(target: H) -> RECT {
    let root = GetAncestor(target, GA_ROOT);
    let mut area: RECT = zeroed();
    GetClientRect(root, &mut area);
    MapWindowPoints(root, target, &mut area as *mut RECT as *mut POINT, 2);
    area
}
fn scroll_background(id: usize) -> u32 {
    match id {
        LIST => NAV,
        INPUT_ID => COMPOSER,
        OUTPUT_ID => CANVAS,
        _ => SURFACE,
    }
}
pub unsafe fn scroll_track(dc: HDC, r: RECT, owner: H, overlay: H) {
    let id = GetDlgCtrlID(owner) as usize;
    if id == OUTPUT_ID {
        draw_chat_background(dc, overlay, r);
    } else if id == LIST && theme::has_background() {
        draw_frost(dc, overlay, r);
    } else {
        fill(dc, r, scroll_background(id));
    }
}
pub unsafe fn scroll_thumb(dc: HDC, r: RECT, owner: H, hover: bool, opacity: u8) {
    let bg = theme::color(scroll_background(GetDlgCtrlID(owner) as usize));
    let fg = theme::scrollbar_color(hover);
    let a = opacity as u32;
    let blended = [0, 8, 16].into_iter().fold(0, |out, shift| {
        out | (((((fg >> shift) & 255) * a + ((bg >> shift) & 255) * (255 - a) + 127) / 255)
            << shift)
    });
    let ob = SelectObject(dc, GetStockObject(DC_BRUSH));
    let op = SelectObject(dc, GetStockObject(DC_PEN));
    SetDCBrushColor(dc, blended);
    SetDCPenColor(dc, blended);
    // Flat two-pixel caps avoid GDI's single center pixel on tiny ellipses.
    let edge = (r.right - r.left >= 4) as i32;
    FillRect(
        dc,
        &RECT {
            left: r.left + edge,
            right: r.right - edge,
            ..r
        },
        GetStockObject(DC_BRUSH),
    );
    if r.bottom - r.top > 2 {
        FillRect(
            dc,
            &RECT {
                top: r.top + 1,
                bottom: r.bottom - 1,
                ..r
            },
            GetStockObject(DC_BRUSH),
        );
    }
    SelectObject(dc, ob);
    SelectObject(dc, op);
}

#[cfg(test)]
mod send_button_tests {
    use super::*;

    fn check_stop_button(square_color: u32) {
        unsafe {
            let screen = GetDC(0);
            let dc = CreateCompatibleDC(screen);
            let bitmap = CreateCompatibleBitmap(screen, 68, 34);
            let old = SelectObject(dc, bitmap);
            fill(
                dc,
                RECT {
                    left: 0,
                    top: 0,
                    right: 68,
                    bottom: 34,
                },
                COMPOSER,
            );
            let send = draw_send(
                dc,
                RECT {
                    left: 0,
                    top: 0,
                    right: 34,
                    bottom: 34,
                },
                INK,
                false,
                false,
            );
            let stop = draw_send(
                dc,
                RECT {
                    left: 34,
                    top: 0,
                    right: 68,
                    bottom: 34,
                },
                INK,
                false,
                true,
            );
            let same_background = (0i32..34).all(|x| {
                (0i32..34).all(|y| {
                    ((x - 17).abs() <= 7 && (y - 17).abs() <= 9)
                        || GetPixel(dc, x, y) == GetPixel(dc, x + 34, y)
                })
            });
            let square = (48..=54).all(|x| (14..=20).all(|y| GetPixel(dc, x, y) == square_color));
            SelectObject(dc, old);
            DeleteObject(bitmap);
            DeleteDC(dc);
            ReleaseDC(0, screen);
            assert!(send && stop && same_background && square);
        }
    }

    #[test]
    fn stop_uses_the_send_circle_with_a_theme_appropriate_square() {
        check_stop_button(rgb(0, 0, 0));
        let mut settings = theme::current();
        settings.apply_preset(theme::LIGHT_PRESET);
        settings.commit().unwrap();
        check_stop_button(rgb(255, 255, 255));
    }
}
