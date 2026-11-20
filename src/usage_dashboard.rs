use super::*;

pub unsafe fn draw(item: &DRAWITEMSTRUCT) {
    let dc = item.hDC;
    appearance::usage_base(dc, item.rcItem);
    APP.with(|state| {
        let Ok(slot) = state.try_borrow() else { return };
        let Some(app) = slot.as_ref() else { return };
        let Some(page) = app.usage_page.as_ref() else {
            return;
        };
        if page.pane != GetParent(item.hwndItem) {
            return;
        }
        let old = SelectObject(dc, SendMessageW(item.hwndItem, WM_GETFONT, 0, 0));
        SetBkMode(dc, TRANSPARENT as i32);
        let dpi = windows_sys::Win32::UI::HiDpi::GetDpiForWindow(item.hwndItem).max(96) as i32;
        let face = theme::client(|settings| settings.ui_face.name());
        let heading = app_font(face, (17 * dpi / 96).max(15), 600);
        let number = app_font(face, (23 * dpi / 96).max(20), 650);
        let view = View {
            dc,
            dpi,
            heading,
            number,
        };
        if page.history_view {
            view.history(item.rcItem, page, &text(GetDlgItem(page.pane, FILTER)));
        } else {
            view.overview(item.rcItem, page, &app.account);
        }
        SelectObject(dc, old);
        for font in [heading, number] {
            if font != 0 {
                DeleteObject(font);
            }
        }
    });
}

struct View {
    dc: HDC,
    dpi: i32,
    heading: HFONT,
    number: HFONT,
}
impl View {
    fn px(&self, size: i32) -> i32 {
        (size * self.dpi / 96).max(1)
    }

    unsafe fn label(&self, left: i32, top: i32, right: i32, caption: &str, muted: bool) {
        appearance::usage_label(
            self.dc,
            RECT {
                left,
                top,
                right,
                bottom: top + self.px(22),
            },
            caption,
            muted,
        );
    }

    unsafe fn title(&self, left: i32, top: i32, right: i32, caption: &str) {
        self.styled(left, top, right, caption, self.heading, 23);
    }

    unsafe fn metric(&self, left: i32, top: i32, right: i32, caption: &str) {
        self.styled(left, top, right, caption, self.number, 30);
    }

    unsafe fn styled(
        &self,
        left: i32,
        top: i32,
        right: i32,
        caption: &str,
        font: HFONT,
        height: i32,
    ) {
        let previous = if font == 0 {
            0
        } else {
            SelectObject(self.dc, font)
        };
        appearance::usage_label(
            self.dc,
            RECT {
                left,
                top,
                right,
                bottom: top + self.px(height),
            },
            caption,
            false,
        );
        if previous != 0 {
            SelectObject(self.dc, previous);
        }
    }

    unsafe fn overview(&self, area: RECT, page: &Page, account: &str) {
        let gap = self.px(13);
        let half = (area.right + area.left) / 2;
        let upper = area.top + (area.bottom - area.top) * 56 / 100;
        let left = RECT {
            right: half - gap / 2,
            bottom: upper,
            ..area
        };
        let right = RECT {
            left: half + gap / 2,
            bottom: upper,
            ..area
        };
        let chart = RECT {
            top: upper + gap,
            ..area
        };
        for rect in [left, right, chart] {
            appearance::usage_card(self.dc, rect);
        }

        let start = left.left + gap;
        let end = left.right - gap;
        self.title(start, area.top + gap, end, "Plan limits");
        self.label(
            start,
            area.top + self.px(30),
            end,
            if account.is_empty() {
                "Your plan"
            } else {
                account
            },
            true,
        );
        let top = area.top + self.px(53);
        let stride = self.px(43);
        let shown = ((upper - top - self.px(1)) / stride).max(1) as usize;
        if page.limits.is_empty() {
            self.label(start, top, end, "No limits reported.", true);
        }
        for (index, row) in page.limits.iter().take(shown).enumerate() {
            let y = top + index as i32 * stride;
            let (name, reset) = row.text.split_once('\n').unwrap_or((&row.text, ""));
            self.label(start, y, end, name.trim_start_matches("Codex · "), false);
            if let Some(percent) = row.percent {
                appearance::usage_meter(
                    self.dc,
                    RECT {
                        left: start,
                        right: end,
                        top: y + self.px(19),
                        bottom: y + self.px(23),
                    },
                    f64::from(percent),
                );
            }
            if !reset.is_empty() {
                self.label(
                    start,
                    y + self.px(23),
                    end,
                    reset.trim_end_matches(" (local time)"),
                    true,
                );
            }
        }
        if page.limits.len() > shown {
            self.label(
                start,
                upper - self.px(21),
                end,
                "More limits in full account analytics.",
                true,
            );
        }

        let start = right.left + gap;
        let end = right.right - gap;
        self.title(start, area.top + gap, end, "Credits & resets");
        for (index, credit) in page.credits.iter().take(5).enumerate() {
            let y = area.top + self.px(32 + index as i32 * 22);
            if y + self.px(19) <= upper {
                self.label(
                    start,
                    y,
                    end,
                    credit.trim_start_matches("Codex · "),
                    index > 1,
                );
            }
        }
        if page.credits.is_empty() {
            self.label(
                start,
                area.top + self.px(34),
                end,
                "No credit information reported.",
                true,
            );
        }

        let start = chart.left + gap;
        let end = chart.right - gap;
        self.label(
            start,
            chart.top + self.px(4),
            end,
            "Recent token activity",
            false,
        );
        let data = page.recent(7);
        if data.is_empty() {
            self.label(
                start,
                chart.top + self.px(26),
                end,
                "No activity reported.",
                true,
            );
        } else {
            let total = data.iter().map(|(_, n)| *n).fold(0, u64::saturating_add);
            self.metric(
                start,
                chart.top + self.px(28),
                end,
                &format!("{} tokens", count(total)),
            );
            self.columns(
                RECT {
                    left: start,
                    right: end,
                    top: chart.top + self.px(60),
                    bottom: chart.bottom - self.px(22),
                },
                &data,
                false,
            );
            if let (Some(first), Some(last)) = (data.first(), data.last()) {
                self.label(
                    start + self.px(53),
                    chart.bottom - self.px(21),
                    end,
                    &format!("{}  –  {} UTC", day_label(first.0), day_label(last.0)),
                    true,
                );
            }
        }
    }

    unsafe fn columns(&self, area: RECT, data: &[(i64, u64)], cumulative: bool) {
        let axis_left = area.left;
        let mut area = area;
        area.left += self.px(53);
        let width = area.right - area.left;
        let height = area.bottom - area.top;
        if width < 10 || height < 6 || data.is_empty() {
            return;
        }
        let count = (width / 4).max(1) as usize;
        let step = data.len().div_ceil(count).max(1);
        let bars: Vec<_> = data
            .chunks(step)
            .map(|group| {
                if cumulative {
                    group.last().map_or(0, |(_, value)| *value)
                } else {
                    group.iter().map(|(_, n)| *n).fold(0, u64::saturating_add)
                }
            })
            .collect();
        let peak = bars.iter().copied().max().unwrap_or(0).max(1);
        let n = bars.len() as i32;
        appearance::usage_axis(self.dc, area);
        let label_end = area.left - self.px(4);
        self.label(
            axis_left,
            area.top - self.px(7),
            label_end,
            &axis_value(peak),
            true,
        );
        self.label(
            axis_left,
            (area.top + area.bottom) / 2 - self.px(10),
            label_end,
            &axis_value(peak / 2),
            true,
        );
        self.label(axis_left, area.bottom - self.px(18), label_end, "0", true);

        for (i, tokens) in bars.into_iter().enumerate() {
            if tokens == 0 {
                continue;
            }
            let left = area.left + i as i32 * width / n;
            let right = area.left + (i as i32 + 1) * width / n;
            let inset = ((right - left) / 5).min(self.px(4));
            let height = ((height - 2) as f64 * tokens as f64 / peak as f64).round() as i32;
            appearance::usage_bar(
                self.dc,
                RECT {
                    left: left + inset,
                    right: right - inset,
                    top: area.bottom - height.max(1),
                    bottom: area.bottom - 1,
                },
            );
        }
    }

    unsafe fn history(&self, area: RECT, page: &Page, query: &str) {
        appearance::usage_card(self.dc, area);
        let left = area.left + self.px(11);
        let right = area.right - self.px(11);
        let query = query.trim().to_lowercase();
        let days = [7, 30, 90, 7300][page.range.min(3)];
        self.title(
            left,
            area.top + self.px(8),
            right,
            GROUPS[page.group.min(GROUPS.len() - 1)],
        );
        if page.group >= 3 {
            self.breakdown(area, left, right, page, &query, days);
            return;
        }

        let mut points = page.recent(days);
        if page.group == 1 {
            let mut weeks = BTreeMap::<i64, u64>::new();
            for (day, tokens) in points {
                let total = weeks.entry(day - (day + 3).rem_euclid(7)).or_default();
                *total = total.saturating_add(tokens);
            }
            points = weeks.into_iter().collect();
        }
        if !query.is_empty() {
            points.retain(|(day, _)| day_label(*day).contains(&query));
        }
        let total = points.iter().map(|(_, n)| *n).fold(0, u64::saturating_add);
        let cumulative = page.group == 2;
        if cumulative {
            let mut sum = 0u64;
            for (_, tokens) in &mut points {
                sum = sum.saturating_add(*tokens);
                *tokens = sum;
            }
        }
        self.label(
            left,
            area.top + self.px(31),
            right,
            &format!("{} tokens in this view", count(total)),
            false,
        );
        let chart_bottom = area.bottom - self.px(75);
        if let (Some(first), Some(last)) = (points.first(), points.last()) {
            self.columns(
                RECT {
                    left,
                    top: area.top + self.px(57),
                    right,
                    bottom: chart_bottom,
                },
                &points,
                cumulative,
            );
            self.label(
                left,
                chart_bottom + self.px(2),
                right,
                &format!("{} – {} UTC", day_label(first.0), day_label(last.0)),
                true,
            );
        } else {
            self.label(
                left,
                area.top + self.px(62),
                right,
                "No history matches this view.",
                true,
            );
        }
        for (index, row) in page.summary.chunks(2).take(2).enumerate() {
            self.label(
                left,
                chart_bottom + self.px(24 + index as i32 * 22),
                right,
                &row.join("  ·  "),
                true,
            );
        }
    }

    unsafe fn breakdown(
        &self,
        area: RECT,
        left: i32,
        right: i32,
        page: &Page,
        query: &str,
        days: i64,
    ) {
        let Some(local) = page.local.as_ref() else {
            self.label(
                left,
                area.top + self.px(34),
                right,
                "Reading recent local chat records…",
                true,
            );
            return;
        };
        self.label(
            left,
            area.top + self.px(30),
            right,
            &format!(
                "Estimates from {} recent local chats{}",
                local.read_chats,
                if local.truncated {
                    " · large logs sampled"
                } else {
                    ""
                }
            ),
            true,
        );
        let groups = page.groups(query, days);
        let Some(peak) = groups.first().map(|(_, n)| (*n).max(1)) else {
            self.label(
                left,
                area.top + self.px(57),
                right,
                "No attributed tokens match this view.",
                true,
            );
            return;
        };
        let sum = groups.iter().map(|(_, n)| *n).fold(0, u64::saturating_add);
        self.label(
            left,
            area.top + self.px(55),
            right,
            &format!("{} tokens in this view", count(sum)),
            false,
        );
        let start = area.top + self.px(81);
        let stride = self.px(32);
        let visible = ((area.bottom - start - self.px(23)) / stride).max(1) as usize;
        for (index, (name, tokens)) in groups.iter().take(visible).enumerate() {
            let top = start + index as i32 * stride;
            self.label(
                left,
                top,
                right,
                &format!(
                    "{name} · {} tokens · {:.1}%",
                    count(*tokens),
                    *tokens as f64 * 100.0 / sum.max(1) as f64
                ),
                false,
            );
            appearance::usage_meter(
                self.dc,
                RECT {
                    left,
                    right,
                    top: top + self.px(20),
                    bottom: top + self.px(25),
                },
                *tokens as f64 * 100.0 / peak as f64,
            );
        }
        if groups.len() > visible {
            self.label(
                left,
                area.bottom - self.px(22),
                right,
                &format!(
                    "{} more groups · filter by name to find them",
                    groups.len() - visible
                ),
                true,
            );
        }
    }
}

fn axis_value(tokens: u64) -> String {
    if tokens >= 1_000_000_000 {
        format!("{:.1}B", tokens as f64 / 1e9)
    } else if tokens >= 1_000_000 {
        format!("{:.1}M", tokens as f64 / 1e6)
    } else if tokens >= 1_000 {
        format!("{:.0}K", tokens as f64 / 1e3)
    } else {
        tokens.to_string()
    }
}
