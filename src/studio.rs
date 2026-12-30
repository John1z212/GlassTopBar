//! Settings panel ("Studio"): a header, the tabs and one scrolling list of rows per tab.

use super::*;
use crate::look::{self, Look};
use crate::renderer::FontFamily;
use i18n::Strings;

const TEXT_PALETTE: [&str; 9] = [
    "#ffffff", "#fde68a", "#fdba74", "#fca5a5", "#f9a8d4", "#c4b5fd", "#93c5fd", "#67e8f9", "#86efac",
];
const ACCENT_PALETTE: [&str; 9] = [
    "#ffffff", "#facc15", "#fb923c", "#f87171", "#f472b6", "#a78bfa", "#60a5fa", "#38bdf8", "#34d399",
];
const TONE_PALETTE: [&str; 9] = [
    "#f472b6", "#fb7185", "#fb923c", "#facc15", "#34d399", "#2dd4bf", "#38bdf8", "#818cf8", "#c084fc",
];
/// Saturation of the colours on the hue strips: pale for text (readable on glass).
const TEXT_SAT: f32 = 0.45;
const ACCENT_SAT: f32 = 0.75;

const ROW_H: f32 = 48.0;
const ROW_GAP: f32 = 8.0;
const COLOR_ROW_H: f32 = 78.0;
/// The plane of shades under an opened colour, and the list of fonts.
const SHADES_H: f32 = 116.0;
const FONT_COLS: usize = 2;
const FONT_LINE_H: f32 = 30.0;
const FONT_LIST_H: f32 = FONT_LINE_H * 7.0;
/// Order row: pills on one line of a side (more go on the next), the height of a line, and the
/// room for a side's name above its pills.
const ORDER_PER_LINE: usize = 8;
const ORDER_LINE_H: f32 = 51.0;
const ORDER_SIDE_HEAD: f32 = 18.0;
/// How fast the order row's pills slide to their new place (per second).
const ORDER_SPRING: f32 = 18.0;

/// Where the rows go and how they are written.
#[derive(Clone, Copy)]
struct Rows<'a> {
    x: f32,
    w: f32,
    view_y: f32,
    view_h: f32,
    accent: Rgba,
    family: &'a str,
    fscale: f32,
    base_w: u16,
    crisp: bool,
}

impl Rows<'_> {
    fn hidden(&self, y: f32, h: f32) -> bool {
        y + h <= self.view_y || y >= self.view_y + self.view_h
    }

    /// Text on the accent: black or white, whichever reads better.
    fn on_accent(&self) -> Rgba {
        ink_on(self.accent)
    }
}

/// Keeps what can be clicked inside the visible part (`y`, `h`) of the list it is in.
fn clip_hits(items: &mut [HitItem], y: f32, h: f32) {
    for item in items {
        let y0 = item.rect.y.max(y);
        item.rect.h = (item.rect.y + item.rect.h).min(y + h) - y0;
        item.rect.y = y0;
    }
}

fn white(a: f32) -> Rgba {
    Rgba::new(1.0, 1.0, 1.0, a)
}

/// Action that flips one on / off setting.
fn toggle(f: fn(&mut AppConfig) -> &mut bool) -> WidgetAction {
    WidgetAction::Toggle(f)
}

/// `#rrggbb` (lower case) from what was typed: with or without `#`, 3 or 6 digits.
pub(super) fn normalize_hex(raw: &str) -> Option<String> {
    let s = raw.trim().trim_start_matches('#').to_ascii_lowercase();
    if !s.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    match s.len() {
        6 => Some(format!("#{s}")),
        3 => Some(s.chars().fold(String::from("#"), |mut out, c| {
            out.push(c);
            out.push(c);
            out
        })),
        _ => None,
    }
}

/// A colour as it is written on the web: a hex code (also `#RRGGBBAA`, `0x...`), `rgb(...)` or
/// `hsl(...)`.
pub(super) fn parse_color(text: &str) -> Option<String> {
    let t = text.trim().to_ascii_lowercase();
    let digits = t.trim_start_matches("0x").trim_start_matches('#').trim_end_matches(';');
    let digits = if digits.len() == 8 { digits.get(..6)? } else { digits };
    if let Some(hex) = normalize_hex(digits) {
        return Some(hex);
    }
    let nums: Vec<f32> = t
        .split(|c: char| !(c.is_ascii_digit() || c == '.'))
        .filter_map(|n| n.parse().ok())
        .collect();
    let &[a, b, c, ..] = nums.as_slice() else {
        return None;
    };
    if t.starts_with("hsl") {
        let (s, l) = ((b / 100.0).min(1.0), (c / 100.0).min(1.0));
        let v = l + s * l.min(1.0 - l);
        let s = if v > 0.0 { 2.0 * (1.0 - l / v) } else { 0.0 };
        return Some(hex_of(hsv_rgba([a, s, v])));
    }
    let one = |n: f32| (n <= 255.0).then_some(n / 255.0);
    Some(hex_of(Rgba::new(one(a)?, one(b)?, one(c)?, 1.0)))
}

fn hex_of(c: Rgba) -> String {
    format!("#{:06x}", c.rgb_key())
}

/// Colour of a hue (0..360), saturation and brightness (0..1).
fn hsv_rgba([hue, sat, val]: [f32; 3]) -> Rgba {
    let h = hue.rem_euclid(360.0) / 60.0;
    let channel = |n: f32| {
        let k = (n + h) % 6.0;
        val * (1.0 - sat * k.min(4.0 - k).clamp(0.0, 1.0))
    };
    Rgba::new(channel(5.0), channel(3.0), channel(1.0), 1.0)
}

/// The other way round (hue 0 for white, greys and black).
fn hsv_of(c: Rgba) -> [f32; 3] {
    let max = c.r.max(c.g).max(c.b);
    let d = max - c.r.min(c.g).min(c.b);
    if d <= 0.0 {
        return [0.0, 0.0, max];
    }
    let h = if max == c.r {
        (c.g - c.b) / d
    } else if max == c.g {
        (c.b - c.r) / d + 2.0
    } else {
        (c.r - c.g) / d + 4.0
    };
    [(h * 60.0).rem_euclid(360.0), d / max, max]
}

/// The fonts to choose from, read when the list opens.
#[derive(Default)]
pub(super) struct FontList {
    all: Vec<FontFamily>,
    /// Those (indices into `all`) whose name has `query` in it
    shown: Vec<usize>,
    pub(super) query: String,
    pub(super) scroll: f32,
    /// Where the list is on screen
    pub(super) rect: RectF,
}

impl FontList {
    /// Segoe comes with Windows; Inter and Plus Jakarta Sans are embedded (SIL OFL).
    const BUILT_IN: [&'static str; 3] = ["Segoe UI Variable Text", "Inter", "Plus Jakarta Sans"];

    fn load(&mut self, system: Vec<FontFamily>, used: &str) {
        self.all = Self::BUILT_IN.map(|n| FontFamily { name: n.to_string(), viet: true }).into();
        let rest = system.into_iter().filter(|f| !Self::BUILT_IN.contains(&f.name.as_str()));
        self.all.extend(rest);
        self.all[Self::BUILT_IN.len()..].sort_by_key(|f| f.name.to_lowercase());
        self.search("");
        let at = self.all.iter().position(|f| f.name.eq_ignore_ascii_case(used)).unwrap_or(0);
        self.scroll = ((at / FONT_COLS) as f32 * FONT_LINE_H - FONT_LIST_H * 0.5).clamp(0.0, self.max_scroll());
    }

    pub(super) fn search(&mut self, text: &str) {
        self.query = text.trim().to_string();
        let q = self.query.to_lowercase();
        self.shown = (0..self.all.len()).filter(|&i| self.all[i].name.to_lowercase().contains(&q)).collect();
        self.scroll = 0.0;
    }

    pub(super) fn max_scroll(&self) -> f32 {
        (self.shown.len().div_ceil(FONT_COLS) as f32 * FONT_LINE_H - FONT_LIST_H).max(0.0)
    }

    pub(super) fn scroll_to(&mut self, part: f32) {
        self.scroll = self.max_scroll() * part.clamp(0.0, 1.0);
    }
}

/// Glass colour of a coloured preset (the last three are the custom one's), `None` for the four
/// plain ones.
fn tone_of(preset: &str, color: &str, strength: f32, light: f32) -> Option<Rgba> {
    match preset {
        "navy" => return Some(Rgba::u8(16, 44, 88, 1.0)),
        "pink" => return Some(Rgba::u8(156, 98, 124, 1.0)),
        "silver" => return Some(Rgba::u8(116, 122, 134, 1.0)),
        "custom" => {}
        _ => return None,
    }
    let c = Rgba::from_hex(&normalize_hex(color)?, 1.0);
    let grey = 0.299 * c.r + 0.587 * c.g + 0.114 * c.b;
    let s = strength.clamp(0.0, 1.0);
    // Never up to full brightness: white text stays readable.
    let v = 0.08 + 0.72 * light.clamp(0.0, 1.0);
    let mix = |ch: f32| (grey + (ch - grey) * s) * v;
    Some(Rgba::new(mix(c.r), mix(c.g), mix(c.b), 1.0))
}

/// The glass presets with the names they are shown under.
fn glass_names(tr: &Strings) -> [(&'static str, &'static str); 8] {
    [
        ("liquid", tr.preset_liquid),
        ("crystal", tr.preset_crystal),
        ("frosted", tr.preset_frosted),
        ("smoked", tr.preset_smoked),
        ("navy", tr.preset_navy),
        ("pink", tr.preset_pink),
        ("silver", tr.preset_silver),
        ("custom", tr.preset_custom),
    ]
}

/// One colour standing for a look's glass, dark enough for light text.
fn swatch(l: &Look) -> Rgba {
    let plain = match l.glass_preset.as_str() {
        "crystal" => Rgba::u8(124, 142, 160, 1.0),
        "frosted" => Rgba::u8(94, 102, 118, 1.0),
        "smoked" => Rgba::u8(34, 36, 44, 1.0),
        _ => Rgba::u8(84, 128, 164, 1.0),
    };
    tone_of(&l.glass_preset, &l.tone_color, l.tone_strength, l.tone_light).unwrap_or(plain)
}

impl UiState {
    /// A colour setting as hue, saturation and brightness.
    fn hsv_in(&self, field: FieldId) -> [f32; 3] {
        let hex = self.read_field_text(field);
        let (of, hsv) = self.picked;
        if of == field && hex_of(hsv_rgba(hsv)).eq_ignore_ascii_case(&hex) {
            return hsv;
        }
        hsv_of(Rgba::from_hex(&hex, 1.0))
    }

    fn pick_hsv(&mut self, field: FieldId, hsv: [f32; 3]) {
        self.picked = (field, hsv);
        *self.color_mut(field) = hex_of(hsv_rgba(hsv));
    }

    pub(super) fn apply_hue(&mut self, id: SliderId, hue: f32) {
        // The strip's right end is red again: stop just before it.
        let hue = hue.clamp(0.0, 359.0);
        let (field, sat) = match id {
            SliderId::TextHue => (FieldId::TextColor, TEXT_SAT),
            SliderId::ToneHue => (FieldId::ToneColor, ACCENT_SAT),
            _ => (FieldId::AccentColor, ACCENT_SAT),
        };
        // The shade stays, unless it is one no hue shows in (white, grey, black).
        let hsv = match self.hsv_in(field) {
            [_, s, v] if (s >= 0.05 && v >= 0.10) || self.shades_open == Some(field) => [hue, s, v],
            _ => [hue, sat, 1.0],
        };
        self.pick_hsv(field, hsv);
    }

    /// The mouse on the open plane of shades.
    pub(super) fn apply_shade(&mut self) {
        if let Some(field) = self.shades_open {
            let p = self.shades_rect;
            let sat = ((self.mouse_x - p.x) / p.w.max(1.0)).clamp(0.0, 1.0);
            let val = 1.0 - ((self.mouse_y - p.y) / p.h.max(1.0)).clamp(0.0, 1.0);
            let [hue, ..] = self.hsv_in(field);
            self.pick_hsv(field, [hue, sat, val]);
        }
    }

    /// Glass colour of the coloured presets, `None` for the four plain ones.
    pub(super) fn glass_tone(&self) -> Option<Rgba> {
        let c = &self.config;
        tone_of(&c.glass_preset, &c.tone_color, c.tone_strength, c.tone_light)
    }

    /// Changes the look or the saved ones, keeping what was there for the Undo button.
    fn change_looks(&mut self, what: LookNote, change: impl FnOnce(&mut AppConfig)) {
        let c = &self.config;
        let (look, glass_saved, looks, sel) = (Look::of(c), c.glass_saved.clone(), c.looks.clone(), c.look_sel);
        change(&mut self.config);
        let after = Look::of(&self.config);
        self.look_undo = Some(LookUndo { look, glass_saved, looks, sel, after, what });
    }

    pub(super) fn look_action(&mut self, act: LookAct) -> Vec<UiEffect> {
        let cur = Look::of(&self.config);
        let is_saved = self.config.looks.iter().any(|l| l.matches(&cur));
        let sel = self.config.look_sel.wrapping_sub(1);
        match act {
            LookAct::Use(i) | LookAct::Delete(i) if i >= self.config.looks.len() => return Vec::new(),
            LookAct::Update | LookAct::Revert if sel >= self.config.looks.len() => return Vec::new(),
            LookAct::Copy => return vec![UiEffect::CopyLook(cur.to_code())],
            LookAct::Paste => return vec![UiEffect::PasteLook],
            LookAct::Add => {
                if is_saved {
                    self.look_note = Some(LookNote::Already);
                    return Vec::new();
                }
                self.change_looks(LookNote::Saved, |c| {
                    c.looks.push(cur);
                    c.look_sel = c.looks.len();
                });
            }
            LookAct::Use(i) => {
                self.change_looks(LookNote::Used, |c| {
                    c.looks[i].clone().apply(c);
                    c.look_sel = i + 1;
                });
                if is_saved {
                    // Nothing was lost by switching.
                    self.look_undo = None;
                }
            }
            LookAct::Delete(i) => self.change_looks(LookNote::Deleted, |c| {
                c.looks.remove(i);
                c.look_sel = match c.look_sel {
                    s if s == i + 1 => 0,
                    s if s > i + 1 => s - 1,
                    s => s,
                };
            }),
            LookAct::Update => self.change_looks(LookNote::Updated, |c| c.looks[sel] = cur),
            LookAct::Revert => self.change_looks(LookNote::Reverted, |c| c.looks[sel].clone().apply(c)),
            LookAct::Undo => {
                let Some(u) = self.look_undo.take() else {
                    return Vec::new();
                };
                u.look.apply(&mut self.config);
                self.config.glass_saved = u.glass_saved;
                self.config.looks = u.looks;
                self.config.look_sel = u.sel;
            }
        }
        vec![UiEffect::SaveConfig]
    }

    /// Text pasted as a look's code (`None` = the clipboard has none): a right one is used at once.
    pub fn paste_look(&mut self, text: Option<&str>) -> Vec<UiEffect> {
        self.dirty = true;
        let Some(look) = text.and_then(Look::from_code) else {
            let empty = text.is_none_or(|t| t.trim().is_empty());
            self.look_note = Some(if empty { LookNote::Empty } else { LookNote::BadCode });
            return Vec::new();
        };
        self.change_looks(LookNote::FromCode, |c| {
            look.apply(c);
            c.look_sel = 0;
        });
        self.look_note = None;
        self.focused_field = None;
        vec![UiEffect::SaveConfig, UiEffect::SetFocusable(false)]
    }

    /// The code for the Copy button is in the clipboard.
    pub fn look_copied(&mut self) {
        self.look_note = Some(LookNote::Copied);
        self.dirty = true;
    }

    /// The pill held in the order row follows the cursor and takes the place it is over (the
    /// nearest side when it is between them), the others making room; the bar is rearranged at
    /// once.
    pub(super) fn drag_bar_pill(&mut self, x: f32, y: f32) {
        let Some(pill) = self.order_drag else {
            return;
        };
        let zones = self.order_zones;
        let off = |z: &RectF| if y < z.y { z.y - y } else { (y - (z.y + z.h)).max(0.0) };
        let sides: &[usize] = if pill == P_MUSIC { &[0, 1, 2] } else { &[0, 2] };
        let Some(&side) = sides.iter().min_by(|&&a, &&b| off(&zones[a]).total_cmp(&off(&zones[b]))) else {
            return;
        };
        let z = zones[side];
        let slot = z.w.max(1.0) / ORDER_PER_LINE as f32;
        let lines = (z.h / ORDER_LINE_H).round().max(1.0);
        let line = ((y - z.y) / ORDER_LINE_H).floor().clamp(0.0, lines - 1.0) as usize;
        let col = ((x - z.x) / slot).floor().clamp(0.0, ORDER_PER_LINE as f32 - 1.0) as usize;
        // Before the pill now at that place (the saved order may also hold the Island there).
        let shown: Vec<usize> = self.bar_groups_shown()[side].iter().copied().filter(|&i| i != pill).collect();
        let saved: Vec<usize> = self.config.bar_groups()[side].iter().copied().filter(|&i| i != pill).collect();
        let at = shown
            .get(line * ORDER_PER_LINE + col)
            .and_then(|b| saved.iter().position(|i| i == b))
            .unwrap_or(saved.len());
        self.order_moved |= self.config.move_bar_pill(pill, side, at);
        self.dirty = true;
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_studio(
        &mut self,
        r: &mut NativeRenderer,
        cx: f32,
        cy: f32,
        cw: f32,
        ch: f32,
        accent: Rgba,
        family: &str,
        fscale: f32,
        base_w: u16,
        crisp: bool,
    ) {
        let x = cx + 16.0;
        let w = cw - 32.0;
        let lang = Lang::from_code(&self.config.language);
        let tr = i18n::tr(lang);

        // Header: back, title, close
        let back = RectF { x, y: cy + 14.0, w: 28.0, h: 28.0 };
        let close = RectF { x: x + w - 28.0, ..back };
        for (rect, action) in [(back, WidgetAction::CloseStudio), (close, WidgetAction::CollapseAll)] {
            let hov = rect.contains(self.mouse_x, self.mouse_y);
            r.fill_circle(rect.x + 14.0, rect.y + 14.0, 14.0, white(if hov { 0.24 } else { 0.12 }));
            self.widgets.push(HitItem { rect, action });
        }
        draw_back_icon(r, back.x + 14.0, back.y + 14.0, white(0.94));
        draw_close_icon(r, close.x + 14.0, close.y + 14.0, white(0.94));
        r.draw_text(
            tr.studio_title,
            x + 38.0,
            cy + 14.0,
            w - 80.0,
            28.0,
            family,
            14.0 * fscale,
            700,
            white(0.96),
            TextAlign::Left,
            crisp,
        );

        // Tabs
        let nav_y = cy + 50.0;
        let nav_h = 30.0;
        r.fill_rounded_rect(x, nav_y, w, nav_h, 15.0, white(0.08));
        let tabs = [
            (StudioTab::General, tr.tab_general),
            (StudioTab::Look, tr.tab_look),
            (StudioTab::Bar, tr.tab_bar),
            (StudioTab::Music, tr.tab_music),
            (StudioTab::Alerts, tr.tab_alerts),
            (StudioTab::Perf, tr.tab_perf),
        ];
        let tab_w = (w - 8.0) / tabs.len() as f32;
        for (i, (tab, label)) in tabs.into_iter().enumerate() {
            let rect = RectF {
                x: x + 4.0 + i as f32 * tab_w,
                y: nav_y + 3.0,
                w: tab_w - 2.0,
                h: nav_h - 6.0,
            };
            let active = self.studio_tab == tab;
            let hov = rect.contains(self.mouse_x, self.mouse_y);
            if active || hov {
                let a = if active { 0.24 } else { 0.10 };
                r.fill_rounded_rect(rect.x, rect.y, rect.w, rect.h, 12.0, white(a));
            }
            r.draw_text(
                label,
                rect.x,
                rect.y,
                rect.w,
                rect.h,
                family,
                12.0 * fscale.min(1.1),
                600,
                white(if active { 1.0 } else { 0.76 }),
                TextAlign::Center,
                crisp,
            );
            self.widgets.push(HitItem {
                rect,
                action: WidgetAction::SelectTab(tab),
            });
        }

        // Rows of the open tab, scrolled and clipped to the rest of the panel
        let view_y = nav_y + nav_h + 10.0;
        let view_h = (cy + ch - view_y - 12.0).max(60.0);
        let c = Rows {
            x,
            w,
            view_y,
            view_h,
            accent,
            family,
            fscale,
            base_w,
            crisp,
        };
        r.push_rect_clip(x, view_y, w, view_h);
        let first_row = self.widgets.len();
        let top = view_y - self.scroll_y;
        let end = match self.studio_tab {
            StudioTab::General => self.tab_general(r, &c, top, lang),
            StudioTab::Look => self.tab_look(r, &c, top, lang),
            StudioTab::Bar => self.tab_bar(r, &c, top, lang),
            StudioTab::Music => self.tab_music(r, &c, top, lang),
            StudioTab::Alerts => self.tab_alerts(r, &c, top, lang),
            StudioTab::Perf => self.tab_perf(r, &c, top, lang),
        };
        r.pop_rect_clip();
        // A control half scrolled out must not take clicks on the tabs above the list.
        clip_hits(&mut self.widgets[first_row..], view_y, view_h);
        self.max_scroll = (end - top - view_h).max(0.0);
        if self.scroll_y > self.max_scroll {
            self.scroll_y = self.max_scroll;
        }
        // Scroll position
        if self.max_scroll > 1.0 {
            let len = (view_h * view_h / (view_h + self.max_scroll)).max(24.0);
            let off = (view_h - len) * (self.scroll_y / self.max_scroll);
            r.fill_rounded_rect(x + w + 5.5, view_y + off, 3.0, len, 1.5, white(0.28));
        }
    }

    fn tab_general(&mut self, r: &mut NativeRenderer, c: &Rows, mut y: f32, lang: Lang) -> f32 {
        let tr = i18n::tr(lang);
        y = self.row_pills(
            r,
            c,
            y,
            tr.lang_title,
            tr.lang_sub,
            &[
                ("English", lang == Lang::En, WidgetAction::SetLanguage("en")),
                ("Tiếng Việt", lang == Lang::Vi, WidgetAction::SetLanguage("vi")),
                ("中文", lang == Lang::Zh, WidgetAction::SetLanguage("zh")),
            ],
        );
        let on = self.config.start_with_windows;
        y = self.row_toggle(r, c, y, tr.startup_title, tr.startup_sub, on, WidgetAction::ToggleStartWithWindows);
        y = self.row_updates(r, c, y, lang);

        let on = self.config.hover_to_open;
        y = self.row_toggle(r, c, y, tr.hover_open_title, tr.hover_open_sub, on, toggle(|c| &mut c.hover_to_open));
        if on {
            let ms = self.config.hover_open_delay_ms;
            let sub = i18n::hover_delay_sub(lang, ms);
            let s = (SliderId::HoverDelay, ms as f32, 0.0, 800.0);
            y = self.row_slider(r, c, y, tr.hover_delay_title, &sub, s, FieldId::HoverDelay, "ms");
        }
        let on = self.config.instant_collapse;
        let act = toggle(|c| &mut c.instant_collapse);
        y = self.row_toggle(r, c, y, tr.instant_collapse_title, tr.instant_collapse_sub, on, act);
        if !on {
            let ms = self.config.auto_collapse_ms;
            let sub = if ms == 0 { tr.auto_collapse_manual } else { tr.auto_collapse_sub };
            let s = (SliderId::AutoCollapse, ms as f32, 0.0, 6000.0);
            y = self.row_slider(r, c, y, tr.auto_collapse_title, sub, s, FieldId::AutoCollapse, "ms");
        }

        let on = self.config.fullscreen_auto_hide;
        let act = toggle(|c| &mut c.fullscreen_auto_hide);
        y = self.row_toggle(r, c, y, tr.fullscreen_hide_title, tr.fullscreen_hide_sub, on, act);
        let on = self.config.ctrl_click_through;
        y = self.row_toggle(r, c, y, tr.ctrl_pass_title, tr.ctrl_pass_sub, on, WidgetAction::ToggleCtrlClickThrough);
        let on = self.config.ghost_mode;
        y = self.row_toggle(r, c, y, tr.ghost_mode_title, tr.ghost_mode_sub, on, WidgetAction::ToggleGhostMode);

        // Reset
        if !c.hidden(y, ROW_H) {
            self.row_card(r, c, y, ROW_H, tr.reset_title, tr.reset_sub, c.w - 106.0);
            let rect = RectF { x: c.x + c.w - 82.0, y: y + 11.0, w: 72.0, h: 26.0 };
            let hov = rect.contains(self.mouse_x, self.mouse_y);
            let fill = Rgba::u8(248, 113, 113, if hov { 0.34 } else { 0.22 });
            r.fill_rounded_rect(rect.x, rect.y, rect.w, rect.h, 10.0, fill);
            r.draw_text(
                tr.reset_btn,
                rect.x,
                rect.y,
                rect.w,
                rect.h,
                c.family,
                11.5 * c.fscale,
                700,
                Rgba::u8(254, 202, 202, 1.0),
                TextAlign::Center,
                c.crisp,
            );
            self.widgets.push(HitItem {
                rect,
                action: WidgetAction::ResetConfig,
            });
        }
        y + ROW_H + ROW_GAP
    }

    fn tab_look(&mut self, r: &mut NativeRenderer, c: &Rows, mut y: f32, lang: Lang) -> f32 {
        let tr = i18n::tr(lang);
        y = self.row_looks(r, c, y, lang);
        y = self.section(r, c, y, tr.sec_colors);
        y = self.row_color(
            r,
            c,
            y,
            tr.text_color_title,
            tr.text_color_sub,
            &TEXT_PALETTE,
            (SliderId::TextHue, TEXT_SAT),
            FieldId::TextColor,
            WidgetAction::SetTextColor,
        );
        y = self.row_color(
            r,
            c,
            y,
            tr.accent_title,
            tr.accent_sub,
            &ACCENT_PALETTE,
            (SliderId::AccentHue, ACCENT_SAT),
            FieldId::AccentColor,
            WidgetAction::SetAccent,
        );
        let on = self.config.ambient_glow;
        y = self.row_toggle(r, c, y, tr.ambient_title, tr.ambient_sub, on, toggle(|c| &mut c.ambient_glow));

        y = self.section(r, c, y, tr.sec_text);
        y = self.row_fonts(r, c, y, tr, lang == Lang::Vi);
        let pct = (self.config.font_scale * 100.0).round();
        let sub = i18n::font_scale_sub(lang, pct);
        let s = (SliderId::FontScale, pct, 85.0, 135.0);
        y = self.row_slider(r, c, y, tr.font_scale_title, &sub, s, FieldId::FontScale, "%");
        let fw = self.config.font_weight;
        let sub = i18n::font_weight_sub(lang, fw);
        let s = (SliderId::FontWeight, fw as f32, 400.0, 700.0);
        y = self.row_slider(r, c, y, tr.font_weight_title, &sub, s, FieldId::FontWeight, "");
        let edge = self.config.font_sharpness.clone();
        let pill = |label, id: &'static str| (label, edge == id, WidgetAction::SetFontSharpness(id));
        let pills = [pill(tr.edge_none, "smooth"), pill(tr.edge_shadow, "crisp"), pill(tr.edge_glow, "glow")];
        y = self.row_pills(r, c, y, tr.text_shadow_title, tr.text_shadow_sub, &pills);

        y = self.section(r, c, y, tr.sec_glass);
        y = self.row_presets(r, c, y, lang);
        if self.config.glass_preset == "custom" {
            y = self.row_color(
                r,
                c,
                y,
                tr.tone_color_title,
                tr.tone_color_sub,
                &TONE_PALETTE,
                (SliderId::ToneHue, ACCENT_SAT),
                FieldId::ToneColor,
                WidgetAction::SetTone,
            );
            let s = (SliderId::ToneStrength, (self.config.tone_strength * 100.0).round(), 0.0, 100.0);
            y = self.row_slider(r, c, y, tr.tone_strength_title, tr.tone_strength_sub, s, FieldId::ToneStrength, "%");
            let s = (SliderId::ToneLight, (self.config.tone_light * 100.0).round(), 0.0, 100.0);
            y = self.row_slider(r, c, y, tr.tone_light_title, tr.tone_light_sub, s, FieldId::ToneLight, "%");
        }
        let pct = (self.config.glass_opacity * 100.0).round();
        let sub = i18n::glass_opacity_sub(lang, pct);
        let s = (SliderId::GlassOpacity, pct, 20.0, 88.0);
        y = self.row_slider(r, c, y, tr.glass_opacity_title, &sub, s, FieldId::GlassOpacity, "%");
        if self.config.ambient_glow {
            let s = (SliderId::ArtStrength, (self.config.art_strength * 100.0).round(), 0.0, 200.0);
            y = self.row_slider(r, c, y, tr.art_strength_title, tr.art_strength_sub, s, FieldId::ArtStrength, "%");
        }
        let pct = (self.config.specular_intensity * 100.0).round();
        let sub = i18n::specular_sub(lang, pct);
        let s = (SliderId::Specular, pct, 0.0, 100.0);
        y = self.row_slider(r, c, y, tr.specular_title, &sub, s, FieldId::Specular, "%");
        let pct = (self.config.shadow_intensity * 100.0).round();
        let sub = i18n::shadow_sub(lang, pct);
        let s = (SliderId::Shadow, pct, 0.0, 100.0);
        y = self.row_slider(r, c, y, tr.shadow_title, &sub, s, FieldId::Shadow, "%");
        let pct = (self.config.scale * 100.0).round();
        let sub = i18n::island_scale_sub(lang, pct);
        let s = (SliderId::IslandScale, pct, 85.0, 125.0);
        self.row_slider(r, c, y, tr.scale_title, &sub, s, FieldId::IslandScale, "%")
    }

    fn tab_bar(&mut self, r: &mut NativeRenderer, c: &Rows, mut y: f32, lang: Lang) -> f32 {
        let tr = i18n::tr(lang);
        let bar = self.bar_mode;
        let shown = |on: bool| if on { tr.clock_shown } else { tr.clock_hidden };

        if bar {
            let pills: Vec<(&str, bool, WidgetAction)> = BAR_STYLES
                .iter()
                .zip(tr.bar_styles)
                .map(|(&id, label)| (label, self.config.bar_style == id, WidgetAction::SetBarStyle(id)))
                .collect();
            y = self.row_pills(r, c, y, tr.bar_style_title, tr.bar_style_sub, &pills);
            let pct = (self.bar_size() * 100.0).round();
            let sub = i18n::bar_size_sub(lang, pct);
            let s = (SliderId::BarSize, pct, BAR_SIZE_MIN * 100.0, BAR_SIZE_MAX * 100.0);
            y = self.row_slider(r, c, y, tr.bar_size_title, &sub, s, FieldId::BarSize, "%");
            y = self.row_order(r, c, y, lang);
        }
        let mut pills = vec![("24h", self.config.clock_24h, toggle(|c| &mut c.clock_24h))];
        if bar {
            pills.push((tr.clock_seconds, self.config.clock_seconds, toggle(|c| &mut c.clock_seconds)));
        }
        let on = self.config.show_clock;
        pills.push((shown(on), on, toggle(|c| &mut c.show_clock)));
        y = self.row_pills(r, c, y, tr.clock_title, tr.clock_sub, &pills);

        if bar {
            let t = local_time_parts();
            let on = self.config.show_date;
            let fmt = self.config.date_format.clone();
            let samples = DATE_FORMATS.map(|id| bar_date_text(id, lang, t.3, t.2, t.1, t.0));
            let mut pills: Vec<(&str, bool, WidgetAction)> = DATE_FORMATS
                .iter()
                .zip(&samples)
                .map(|(&id, s)| (s.as_str(), fmt == id, WidgetAction::SetDateFormat(id)))
                .collect();
            pills.push((shown(on), on, toggle(|c| &mut c.show_date)));
            y = self.row_pills_open(r, c, y, tr.date_title, tr.date_sub, &pills, Some("date"));
        }

        // Top Bar: how each pill's popup opens, beside its switch.
        let open = |key: &'static str| bar.then_some(key);
        let on = self.config.show_sys_stats;
        let act = toggle(|c| &mut c.show_sys_stats);
        y = self.row_toggle_open(r, c, y, tr.sys_stats_title, tr.sys_stats_sub, on, act, open("sysmon"));
        if bar {
            let on = self.config.show_active_window;
            let act = toggle(|c| &mut c.show_active_window);
            y = self.row_toggle(r, c, y, tr.active_title, tr.active_sub, on, act);
        }
        let on = self.config.show_battery;
        y = self.row_toggle(r, c, y, tr.battery_title, tr.battery_sub, on, toggle(|c| &mut c.show_battery));
        if bar {
            let on = self.config.show_wifi;
            let act = toggle(|c| &mut c.show_wifi);
            y = self.row_toggle_open(r, c, y, tr.wifi_title, tr.wifi_sub, on, act, Some("wifi"));
            let on = self.config.show_bluetooth;
            let act = toggle(|c| &mut c.show_bluetooth);
            y = self.row_toggle_open(r, c, y, tr.bt_title, tr.bt_sub, on, act, Some("bluetooth"));
            let on = self.config.show_kbd_lang;
            let act = toggle(|c| &mut c.show_kbd_lang);
            y = self.row_toggle_open(r, c, y, tr.kbd_title, tr.kbd_sub, on, act, Some("keyboard"));
            let on = self.config.show_recycle_bin;
            let act = toggle(|c| &mut c.show_recycle_bin);
            y = self.row_toggle_open(r, c, y, tr.bin_title, tr.bin_sub, on, act, Some("bin"));
            let on = self.config.show_tray;
            let act = toggle(|c| &mut c.show_tray);
            y = self.row_toggle_open(r, c, y, tr.tray_title, tr.tray_sub, on, act, Some("tray"));
        }
        let on = self.config.show_privacy_dots;
        let act = toggle(|c| &mut c.show_privacy_dots);
        self.row_toggle_open(r, c, y, tr.privacy_dots_title, tr.privacy_dots_sub, on, act, open("privacy"))
    }

    fn tab_music(&mut self, r: &mut NativeRenderer, c: &Rows, mut y: f32, lang: Lang) -> f32 {
        let tr = i18n::tr(lang);
        let viz = self.config.visualizer_style.clone();
        let bars = viz != "pulse" && viz != "classic";
        let pills = [
            (tr.viz_bars, bars, WidgetAction::SetVisualizerStyle("bars")),
            (tr.viz_pulse, viz == "pulse", WidgetAction::SetVisualizerStyle("pulse")),
            (tr.viz_classic, viz == "classic", WidgetAction::SetVisualizerStyle("classic")),
        ];
        y = self.row_pills(r, c, y, tr.viz_style_title, tr.viz_style_sub, &pills);
        let slim = self.config.progress_style == "slim";
        let pills = [
            (tr.prog_wavy, !slim, WidgetAction::SetProgressStyle("wavy")),
            (tr.prog_slim, slim, WidgetAction::SetProgressStyle("slim")),
        ];
        y = self.row_pills(r, c, y, tr.progress_style_title, tr.progress_style_sub, &pills);
        // Ignores short social / feed videos (TikTok, Facebook, Threads, Shorts)
        let on = self.config.web_browsing_mode;
        let act = toggle(|c| &mut c.web_browsing_mode);
        y = self.row_toggle(r, c, y, tr.web_browse_title, tr.web_browse_sub, on, act);
        let on = self.config.find_covers;
        y = self.row_toggle(r, c, y, tr.find_covers_title, tr.find_covers_sub, on, toggle(|c| &mut c.find_covers));
        // Media apps hidden from the island, each with a button to bring it back
        for (i, app) in self.config.media_hidden.clone().iter().enumerate() {
            let pill = [(tr.media_show, false, WidgetAction::UnhideMedia(i))];
            y = self.row_pills(r, c, y, &app.name, tr.media_hidden_sub, &pill);
        }

        let on = self.config.show_lyrics;
        y = self.row_toggle(r, c, y, tr.lyrics_title, tr.lyrics_sub, on, WidgetAction::ToggleLyrics);
        if !on {
            return y;
        }
        let lines = self.config.lyrics_idle_lines.clamp(1, 3);
        let dyn_w = self.config.lyrics_dynamic_width;
        let width_lbl = if dyn_w { tr.lyrics_width_dyn } else { tr.lyrics_width_fixed };
        let pills = [
            (tr.lyrics_icon, self.config.lyrics_show_icon, WidgetAction::ToggleLyricsIcon),
            ("1", lines == 1, WidgetAction::SetLyricsIdleLines(1)),
            ("2", lines == 2, WidgetAction::SetLyricsIdleLines(2)),
            ("3", lines == 3, WidgetAction::SetLyricsIdleLines(3)),
            (width_lbl, dyn_w, WidgetAction::ToggleLyricsDynamicWidth),
        ];
        y = self.row_pills(r, c, y, tr.lyrics_style_title, tr.lyrics_style_sub, &pills);
        let la = self.config.lyrics_align.clone();
        let center = la != "left" && la != "right";
        let pills = [
            (tr.lyrics_align_left, la == "left", WidgetAction::SetLyricsAlign("left")),
            (tr.lyrics_align_center, center, WidgetAction::SetLyricsAlign("center")),
            (tr.lyrics_align_right, la == "right", WidgetAction::SetLyricsAlign("right")),
        ];
        y = self.row_pills(r, c, y, tr.lyrics_align_title, tr.lyrics_align_sub, &pills);
        // Two and three lines always use the default transition
        if lines == 1 {
            let lt = self.config.lyrics_transition.clone();
            let pill = |label, id: &'static str| {
                let on = lt == id || (id == "fade" && lt == "wipe");
                (label, on, WidgetAction::SetLyricsTransition(id))
            };
            let pills = [
                pill(tr.trans_fade, "fade"),
                pill(tr.trans_slide, "slide"),
                pill(tr.trans_karaoke, "karaoke"),
                pill(tr.trans_none, "none"),
            ];
            y = self.row_pills(r, c, y, tr.lyrics_trans_title, tr.lyrics_trans_sub, &pills);
        }
        let v = self.config.lyrics_transition_speed.clamp(0.3, 2.5);
        let sub = i18n::lyrics_speed_sub(lang, v);
        let s = (SliderId::LyricsTransSpeed, v, 0.3, 2.5);
        y = self.row_slider(r, c, y, tr.lyrics_speed_title, &sub, s, FieldId::LyricsTransSpeed, "x");
        let v = self.config.lyrics_offset_secs.clamp(-60.0, 60.0);
        let sub = i18n::lyrics_offset_sub(lang, v);
        let s = (SliderId::LyricsOffset, v, -5.0, 5.0);
        y = self.row_slider(r, c, y, tr.lyrics_offset_title, &sub, s, FieldId::LyricsOffset, "s");
        let on = self.config.auto_bt_lyrics_offset;
        let act = WidgetAction::ToggleAutoBtLyricsOffset;
        y = self.row_toggle(r, c, y, tr.lyrics_bt_auto_title, tr.lyrics_bt_auto_sub, on, act);
        if on {
            let v = self.config.lyrics_bt_offset_secs.clamp(-60.0, 60.0);
            let sub = i18n::lyrics_offset_sub(lang, v);
            let s = (SliderId::LyricsBtOffset, v, -5.0, 5.0);
            y = self.row_slider(r, c, y, tr.lyrics_bt_offset_title, &sub, s, FieldId::LyricsBtOffset, "s");
        }
        y
    }

    fn tab_alerts(&mut self, r: &mut NativeRenderer, c: &Rows, mut y: f32, lang: Lang) -> f32 {
        let tr = i18n::tr(lang);
        let on = self.config.show_notifications;
        y = self.row_toggle(r, c, y, tr.notif_title, tr.notif_sub, on, toggle(|c| &mut c.show_notifications));
        if on {
            let secs = ((self.config.notif_duration_ms + 500) / 1000).clamp(2, 15);
            let sub = i18n::notif_duration_sub(lang, secs);
            let s = (SliderId::NotifDuration, secs as f32, 2.0, 15.0);
            y = self.row_slider(r, c, y, tr.notif_duration_title, &sub, s, FieldId::NotifDuration, "s");
        }
        let on = self.config.show_volume_hud;
        y = self.row_toggle(r, c, y, tr.vol_hud_title, tr.vol_hud_sub, on, toggle(|c| &mut c.show_volume_hud));
        let on = self.config.show_system_huds;
        self.row_toggle(r, c, y, tr.sys_huds_title, tr.sys_huds_sub, on, toggle(|c| &mut c.show_system_huds))
    }

    fn tab_perf(&mut self, r: &mut NativeRenderer, c: &Rows, mut y: f32, lang: Lang) -> f32 {
        let tr = i18n::tr(lang);
        // This PC and the app's own memory, with the Trim RAM button
        let h = 36.0;
        if !c.hidden(y, h) {
            r.fill_rounded_rect(c.x, y, c.w, h, 12.0, c.accent.with_alpha(0.14));
            r.draw_rounded_rect(c.x, y, c.w, h, 12.0, 1.0, c.accent.with_alpha(0.32));
            let txt = format!(
                "{}Hz  |  RAM: {:.1} MB  |  {}C · {:.0}GB",
                self.hardware.detected_refresh_hz,
                self.hardware.app_ram_mb,
                self.hardware.cpu_cores,
                self.hardware.total_ram_gb,
            );
            let size = 11.5 * c.fscale;
            let w = c.w - 100.0;
            r.draw_text(&txt, c.x + 12.0, y, w, h, c.family, size, 600, white(0.95), TextAlign::Left, c.crisp);
            let rect = RectF { x: c.x + c.w - 82.0, y: y + 6.0, w: 74.0, h: 24.0 };
            let hov = rect.contains(self.mouse_x, self.mouse_y);
            let fill = Rgba::u8(52, 211, 153, if hov { 0.36 } else { 0.22 });
            r.fill_rounded_rect(rect.x, rect.y, rect.w, rect.h, 12.0, fill);
            r.draw_rounded_rect(rect.x, rect.y, rect.w, rect.h, 12.0, 1.0, Rgba::u8(52, 211, 153, 0.5));
            r.draw_text(
                tr.trim_ram,
                rect.x,
                rect.y,
                rect.w,
                rect.h,
                c.family,
                11.0 * c.fscale,
                700,
                Rgba::u8(167, 243, 208, 1.0),
                TextAlign::Center,
                c.crisp,
            );
            self.widgets.push(HitItem {
                rect,
                action: WidgetAction::TrimRam,
            });
        }
        y += h + ROW_GAP;

        // Target refresh rate: Auto, or a number
        if !c.hidden(y, ROW_H) {
            let auto = self.config.target_fps == 0;
            let sub = i18n::target_fps_sub(lang, self.config.target_fps, self.hardware.detected_refresh_hz);
            let aw = (r.measure_text_width(tr.auto, c.family, 11.0 * c.fscale, 600) + 18.0).max(48.0);
            self.row_card(r, c, y, ROW_H, tr.target_fps_title, &sub, c.w - 116.0 - aw);
            let rect = RectF { x: c.x + c.w - 86.0 - aw, y: y + 12.0, w: aw, h: 24.0 };
            self.pill(r, c, rect, tr.auto, auto, WidgetAction::SetTargetFpsAuto);
            self.field_box(r, c, y + 11.0, FieldId::TargetFps, "Hz");
        }
        y += ROW_H + ROW_GAP;

        let on = self.config.memory_mode != "performance";
        let act = WidgetAction::SetMemoryMode(if on { "performance" } else { "ultra-low" });
        y = self.row_toggle(r, c, y, tr.ram_mode_title, tr.ram_mode_sub, on, act);
        let v = self.config.animation_speed;
        let sub = i18n::anim_speed_sub(lang, v);
        let s = (SliderId::AnimSpeed, v, 0.3, 2.0);
        y = self.row_slider(r, c, y, tr.anim_speed_title, &sub, s, FieldId::AnimSpeed, "x");
        let on = self.config.reduce_motion;
        self.row_toggle(r, c, y, tr.motion_title, tr.motion_sub, on, toggle(|c| &mut c.reduce_motion))
    }

    fn section(&self, r: &mut NativeRenderer, c: &Rows, y: f32, title: &str) -> f32 {
        if !c.hidden(y, 20.0) {
            let (w, size) = (c.w - 8.0, 11.0 * c.fscale);
            r.draw_text(title, c.x + 4.0, y, w, 18.0, c.family, size, 700, white(0.55), TextAlign::Left, c.crisp);
        }
        y + 24.0
    }

    /// Card background with the title and the line under it (`text_w` wide).
    #[allow(clippy::too_many_arguments)]
    fn row_card(&self, r: &mut NativeRenderer, c: &Rows, y: f32, h: f32, title: &str, sub: &str, text_w: f32) {
        r.fill_rounded_rect(c.x, y, c.w, h, 14.0, white(0.08));
        let text_w = text_w.max(110.0);
        let (x, size) = (c.x + 12.0, 12.0 * c.fscale);
        r.draw_text(title, x, y + 7.0, text_w, 17.0, c.family, size, 600, white(0.96), TextAlign::Left, c.crisp);
        let size = 11.0 * c.fscale;
        r.draw_text(sub, x, y + 24.0, text_w, 16.0, c.family, size, c.base_w, white(0.65), TextAlign::Left, c.crisp);
    }

    /// One choice button.
    #[allow(clippy::too_many_arguments)]
    fn pill(
        &mut self,
        r: &mut NativeRenderer,
        c: &Rows,
        rect: RectF,
        label: &str,
        active: bool,
        action: WidgetAction,
    ) {
        let hov = rect.contains(self.mouse_x, self.mouse_y);
        // The chosen one is filled with the accent.
        let fill = match (active, hov) {
            (true, _) => c.accent,
            (false, true) => white(0.18),
            (false, false) => white(0.10),
        };
        r.fill_rounded_rect(rect.x, rect.y, rect.w, rect.h, 12.0, fill);
        r.draw_text(
            label,
            rect.x,
            rect.y,
            rect.w,
            rect.h,
            c.family,
            11.0 * c.fscale,
            if active { 700 } else { 600 },
            if active { c.on_accent() } else { white(0.82) },
            TextAlign::Center,
            c.crisp,
        );
        self.widgets.push(HitItem { rect, action });
    }

    /// "Hover" / "Click": how pill `key`'s popup opens, ending at `right`. Dim (every popup opens
    /// on a click) while hovering opens nothing. Returns the room it takes.
    fn open_btn(&mut self, r: &mut NativeRenderer, c: &Rows, right: f32, y: f32, key: &'static str) -> f32 {
        let tr = i18n::tr(Lang::from_code(&self.config.language));
        let size = 11.0 * c.fscale;
        let w = [tr.open_hover, tr.open_click]
            .map(|t| r.measure_text_width(t, c.family, size, 600))
            .into_iter()
            .fold(0.0f32, f32::max)
            .ceil()
            + 20.0;
        let rect = RectF { x: right - w, y: y + 12.0, w, h: 24.0 };
        let enabled = self.config.hover_to_open;
        let label = if self.hover_opens(key) { tr.open_hover } else { tr.open_click };
        let hov = enabled && rect.contains(self.mouse_x, self.mouse_y);
        let a = if enabled { 1.0 } else { 0.4 };
        r.fill_rounded_rect(rect.x, rect.y, rect.w, rect.h, 12.0, white(if hov { 0.18 } else { 0.10 } * a));
        r.draw_text(label, rect.x, rect.y, rect.w, rect.h, c.family, size, 600, white(0.82 * a), TextAlign::Center, c.crisp);
        if enabled {
            self.widgets.push(HitItem { rect, action: WidgetAction::ToggleClickOpen(key) });
        }
        w + 8.0
    }

    #[allow(clippy::too_many_arguments)]
    fn row_pills(
        &mut self,
        r: &mut NativeRenderer,
        c: &Rows,
        y: f32,
        title: &str,
        sub: &str,
        pills: &[(&str, bool, WidgetAction)],
    ) -> f32 {
        self.row_pills_open(r, c, y, title, sub, pills, None)
    }

    /// Choice buttons, and left of them the button choosing how pill `open`'s popup opens.
    #[allow(clippy::too_many_arguments)]
    fn row_pills_open(
        &mut self,
        r: &mut NativeRenderer,
        c: &Rows,
        y: f32,
        title: &str,
        sub: &str,
        pills: &[(&str, bool, WidgetAction)],
        open: Option<&'static str>,
    ) -> f32 {
        if !c.hidden(y, ROW_H) {
            let widths: Vec<f32> = pills
                .iter()
                .map(|p| (r.measure_text_width(p.0, c.family, 11.0 * c.fscale, 600) + 18.0).max(34.0))
                .collect();
            let total = widths.iter().sum::<f32>() + pills.len().saturating_sub(1) as f32 * 5.0;
            let btn_w = open.map_or(0.0, |key| self.open_btn(r, c, c.x + c.w - 18.0 - total, y, key));
            self.row_card(r, c, y, ROW_H, title, sub, c.w - total - 30.0 - btn_w);
            let mut x = c.x + c.w - 10.0 - total;
            for ((label, active, action), w) in pills.iter().zip(widths) {
                let rect = RectF { x, y: y + 12.0, w, h: 24.0 };
                self.pill(r, c, rect, label, *active, action.clone());
                x += w + 5.0;
            }
        }
        y + ROW_H + ROW_GAP
    }

    /// The font in use, and under it the list to choose another from, each written in itself.
    fn row_fonts(&mut self, r: &mut NativeRenderer, c: &Rows, y: f32, tr: &Strings, viet: bool) -> f32 {
        let open = self.fonts.is_some();
        let h = if open { ROW_H + 36.0 + FONT_LIST_H + 12.0 } else { ROW_H };
        if open {
            self.reveal_row(c, y, h);
        }
        if c.hidden(y, h) {
            if let Some(f) = &mut self.fonts {
                f.rect = RectF::default();
            }
            return y + h + ROW_GAP;
        }
        let used = self.config.font_family.clone();
        let size = 11.0 * c.fscale;
        let w = (r.measure_text_width(&used, &used, size, 600) + 42.0).clamp(90.0, 230.0);
        self.row_card(r, c, y, h, tr.font_family_title, tr.font_family_sub, c.w - w - 30.0);
        let rect = RectF { x: c.x + c.w - 10.0 - w, y: y + 12.0, w, h: 24.0 };
        self.drop_pill(r, c, rect, &used, &used, open, WidgetAction::ToggleFonts);
        let Some(mut fonts) = self.fonts.take() else {
            return y + h + ROW_GAP;
        };
        if fonts.all.is_empty() {
            fonts.load(r.font_families(), &used);
        }

        let x = c.x + 12.0;
        let w = c.w - 24.0;
        let field = RectF { x, y: y + ROW_H, w, h: 28.0 };
        let inner = RectF { x: x + 10.0, w: w - 20.0, ..field };
        if self.field_frame(r, c, field, FieldId::FontSearch) {
            self.edit_line(r, c, inner, size, TextAlign::Left);
        } else {
            let (text, a) = if fonts.query.is_empty() { (tr.font_search, 0.55) } else { (fonts.query.as_str(), 0.98) };
            r.draw_text(text, inner.x, field.y, inner.w, 28.0, c.family, size, 600, white(a), TextAlign::Left, c.crisp);
        }

        let list = RectF { x, y: y + ROW_H + 36.0, w, h: FONT_LIST_H };
        fonts.rect = list;
        if fonts.shown.is_empty() {
            r.draw_text(tr.font_none, x, list.y, w, 60.0, c.family, size, 600, white(0.6), TextAlign::Center, c.crisp);
        }
        r.push_rect_clip(list.x, list.y, list.w, list.h);
        let first = self.widgets.len();
        let cell = (w - 12.0) / FONT_COLS as f32;
        let from = (fonts.scroll / FONT_LINE_H) as usize * FONT_COLS;
        let lines = (FONT_LIST_H / FONT_LINE_H) as usize + 2;
        for (i, &f) in fonts.shown.iter().enumerate().skip(from).take(lines * FONT_COLS) {
            let rect = RectF {
                x: x + (i % FONT_COLS) as f32 * cell,
                y: list.y + (i / FONT_COLS) as f32 * FONT_LINE_H - fonts.scroll,
                w: cell - 6.0,
                h: FONT_LINE_H - 4.0,
            };
            if c.hidden(rect.y, rect.h) || rect.y >= list.y + list.h {
                continue;
            }
            let f = &fonts.all[f];
            let active = f.name.eq_ignore_ascii_case(&used);
            let hov = list.contains(self.mouse_x, self.mouse_y) && rect.contains(self.mouse_x, self.mouse_y);
            let (fill, ink) = match (active, hov) {
                (true, _) => (c.accent, c.on_accent()),
                (false, true) => (white(0.18), white(0.96)),
                (false, false) => (white(0.06), white(0.90)),
            };
            r.fill_rounded_rect(rect.x, rect.y, rect.w, rect.h, 10.0, fill);
            let mut tw = rect.w - 20.0;
            if viet && !f.viet {
                let (size, col) = (9.5 * c.fscale, ink.with_alpha(ink.a * 0.6));
                let nw = r.measure_text_width(tr.font_no_viet, c.family, size, 600) + 4.0;
                let nx = rect.x + rect.w - 10.0 - nw;
                r.draw_text(tr.font_no_viet, nx, rect.y, nw, rect.h, c.family, size, 600, col, TextAlign::Right, c.crisp);
                tw -= nw + 6.0;
            }
            let (tx, size) = (rect.x + 10.0, 12.5 * c.fscale);
            r.draw_text(&f.name, tx, rect.y, tw, rect.h, &f.name, size, 500, ink, TextAlign::Left, c.crisp);
            self.widgets.push(HitItem { rect, action: WidgetAction::SetFontFamily(f.name.clone()) });
        }
        r.pop_rect_clip();
        clip_hits(&mut self.widgets[first..], list.y, list.h);
        let max = fonts.max_scroll();
        if max > 1.0 {
            let len = (list.h * list.h / (list.h + max)).max(24.0);
            let bar = RectF { x: x + w - 12.0, w: 16.0, ..list };
            let hov = bar.contains(self.mouse_x, self.mouse_y);
            let thumb = list.y + (list.h - len) * fonts.scroll / max;
            r.fill_rounded_rect(x + w - 5.0, thumb, 4.0, len, 2.0, white(if hov { 0.55 } else { 0.32 }));
            let action = WidgetAction::DragSlider { id: SliderId::FontScroll, min: 0.0, max: 1.0 };
            self.widgets.push(HitItem { rect: bar, action });
        }
        self.fonts = Some(fonts);
        y + h + ROW_GAP
    }

    /// Scrolls a row that just opened until all of it shows (from the next frame on).
    fn reveal_row(&mut self, c: &Rows, y: f32, h: f32) {
        if std::mem::take(&mut self.reveal) {
            let below = (y + h + ROW_GAP) - (c.view_y + c.view_h);
            self.scroll_y += below.min(y - c.view_y).max(0.0);
            self.draw_again = true;
        }
    }

    /// A button that opens something under it: its text, and an arrow pointing where it opens.
    #[allow(clippy::too_many_arguments)]
    fn drop_pill(
        &mut self,
        r: &mut NativeRenderer,
        c: &Rows,
        rect: RectF,
        label: &str,
        font: &str,
        open: bool,
        action: WidgetAction,
    ) {
        let hov = rect.contains(self.mouse_x, self.mouse_y);
        r.fill_rounded_rect(rect.x, rect.y, rect.w, rect.h, 12.0, white(if hov || open { 0.20 } else { 0.11 }));
        let (x, w, size) = (rect.x + 11.0, rect.w - 32.0, 11.0 * c.fscale);
        r.draw_text(label, x, rect.y, w, rect.h, font, size, 600, white(0.94), TextAlign::Left, c.crisp);
        let (ax, ay) = (rect.x + rect.w - 14.0, rect.y + rect.h * 0.5);
        let d = if open { -2.0 } else { 2.0 };
        r.draw_polyline(&[(ax - 3.6, ay - d), (ax, ay + d), (ax + 3.6, ay - d)], 1.6, r.ink(white(0.8)));
        self.widgets.push(HitItem { rect, action });
    }

    /// The saved looks as little previews, what just happened to them, and the code to share one.
    fn row_looks(&mut self, r: &mut NativeRenderer, c: &Rows, y: f32, lang: Lang) -> f32 {
        const COLS: usize = 3;
        const CARD_H: f32 = 64.0;
        let tr = i18n::tr(lang);
        let gap = 6.0;
        let saved = self.config.looks.clone();
        let cells = (saved.len() + 1).min(look::MAX_SAVED);
        let cards_h = cells.div_ceil(COLS) as f32 * (CARD_H + gap);
        let h = 46.0 + cards_h + 70.0;
        if c.hidden(y, h) {
            return y + h + ROW_GAP;
        }
        self.row_card(r, c, y, h, tr.look_title, tr.look_sub, c.w - 24.0);
        let cur = Look::of(&self.config);
        // Of two that are the same, the one clicked
        let sel = self.config.look_sel.checked_sub(1).filter(|&i| i < saved.len());
        let used = sel.filter(|&i| saved[i].matches(&cur)).or_else(|| saved.iter().position(|l| l.matches(&cur)));
        if let Some(i) = used {
            // Also when it was put together by hand: what is changed next is changed from this one.
            self.config.look_sel = i + 1;
        }
        let changed = sel.filter(|_| used.is_none());

        let x0 = c.x + 12.0;
        let w = (c.w - 24.0 - gap * (COLS - 1) as f32) / COLS as f32;
        for i in 0..cells {
            let rect = RectF {
                x: x0 + (i % COLS) as f32 * (w + gap),
                y: y + 46.0 + (i / COLS) as f32 * (CARD_H + gap),
                w,
                h: CARD_H,
            };
            match saved.get(i) {
                Some(l) => {
                    let mark = if used == Some(i) { 1.0 } else if changed == Some(i) { 0.45 } else { 0.0 };
                    self.look_card(r, c, rect, i, l, mark, tr);
                }
                None => self.look_add_card(r, c, rect, used.is_some(), tr),
            }
        }

        let y1 = y + 46.0 + cards_h;
        let undo = self.look_undo.as_ref().filter(|u| u.after == cur).map(|u| u.what);
        let mut acts: Vec<(&str, LookAct)> = Vec::new();
        let state = if let Some(what) = undo {
            acts.push((tr.look_undo, LookAct::Undo));
            tr.look_notes[what as usize]
        } else if changed.is_some() {
            acts.push((tr.look_update, LookAct::Update));
            acts.push((tr.look_revert, LookAct::Revert));
            tr.look_changed
        } else {
            tr.look_hint
        };
        let text = self.look_note.map_or(state, |n| tr.look_notes[n as usize]);
        let mut right = c.x + c.w - 12.0;
        for (label, act) in acts.into_iter().rev() {
            let bw = r.measure_text_width(label, c.family, 11.0 * c.fscale, 600) + 24.0;
            right -= bw;
            self.pill(r, c, RectF { x: right, y: y1, w: bw, h: 24.0 }, label, false, WidgetAction::Look(act));
            right -= gap;
        }
        let size = 11.0 * c.fscale;
        r.draw_text(text, x0, y1, right - x0, 24.0, c.family, size, 600, white(0.82), TextAlign::Left, c.crisp);

        let y2 = y1 + 30.0;
        let copy_w = r.measure_text_width(tr.look_copy, c.family, size, 600) + 26.0;
        let paste_w = r.measure_text_width(tr.look_paste, c.family, size, 600) + 26.0;
        let copy = RectF { x: c.x + c.w - 12.0 - copy_w, y: y2, w: copy_w, h: 28.0 };
        let paste = RectF { x: copy.x - gap - paste_w, y: y2, w: paste_w, h: 28.0 };
        let field = RectF { x: x0, y: y2, w: paste.x - gap - x0, h: 28.0 };
        let inner = RectF { x: field.x + 10.0, w: field.w - 20.0, ..field };
        if self.field_frame(r, c, field, FieldId::LookCode) {
            self.edit_line(r, c, inner, size, TextAlign::Left);
        } else {
            let (text, col) = (tr.look_code_hint, white(0.55));
            r.draw_text(text, inner.x, y2, inner.w, 28.0, c.family, size, 600, col, TextAlign::Left, c.crisp);
        }
        self.pill(r, c, paste, tr.look_paste, false, WidgetAction::Look(LookAct::Paste));
        self.pill(r, c, copy, tr.look_copy, false, WidgetAction::Look(LookAct::Copy));
        y + h + ROW_GAP
    }

    /// One saved look: a piece of bar in its colours, its glass's name, and the button to delete
    /// it. `mark` = how strongly it is outlined as the one in use.
    #[allow(clippy::too_many_arguments)]
    fn look_card(&mut self, r: &mut NativeRenderer, c: &Rows, rect: RectF, i: usize, l: &Look, mark: f32, tr: &Strings) {
        let (mx, my) = (self.mouse_x, self.mouse_y);
        let del = RectF { x: rect.x + rect.w - 26.0, y: rect.y + 38.0, w: 24.0, h: 24.0 };
        let hov = rect.contains(mx, my) && !del.contains(mx, my);
        r.fill_rounded_rect(rect.x, rect.y, rect.w, rect.h, 13.0, white(if hov { 0.18 } else { 0.10 }));
        if mark > 0.0 {
            r.draw_rounded_rect(rect.x, rect.y, rect.w, rect.h, 13.0, 1.8, c.accent.with_alpha(mark));
        }

        let bar = RectF { x: rect.x + 6.0, y: rect.y + 6.0, w: rect.w - 12.0, h: 30.0 };
        let mid = bar.y + bar.h * 0.5;
        r.fill_rounded_rect(bar.x, bar.y, bar.w, bar.h, 9.0, swatch(l));
        let accent = Rgba::from_hex(&l.accent_color, 1.0);
        r.draw_circle(bar.x + 15.0, mid, 5.5, 2.4, accent);
        for (k, bh) in [7.0, 13.0, 9.0].into_iter().enumerate() {
            r.fill_rounded_rect(bar.x + 27.0 + k as f32 * 4.5, mid - bh * 0.5, 2.6, bh, 1.3, accent);
        }
        // Just off white, so it isn't drawn in the text colour in use now.
        let t = Rgba::from_hex(&l.text_color, 1.0);
        let text = Rgba::new(t.r.min(0.975), t.g.min(0.975), t.b.min(0.975), 1.0);
        let (tx, tw, size) = (bar.x + 44.0, bar.w - 54.0, 12.5 * c.fscale);
        r.draw_text("12:45", tx, bar.y, tw, bar.h, &l.font_family, size, l.font_weight, text, TextAlign::Right, c.crisp);

        let name = glass_names(tr).into_iter().find(|(id, _)| *id == l.glass_preset).map_or("", |n| n.1);
        let weight = if mark > 0.0 { 700 } else { 600 };
        let (nx, nw, size) = (rect.x + 11.0, rect.w - 40.0, 11.0 * c.fscale);
        r.draw_text(name, nx, del.y, nw, 24.0, c.family, size, weight, white(0.92), TextAlign::Left, c.crisp);
        self.widgets.push(HitItem { rect, action: WidgetAction::Look(LookAct::Use(i)) });

        let (dx, dy) = (del.x + 12.0, del.y + 12.0);
        let on = del.contains(mx, my);
        if on {
            r.fill_circle(dx, dy, 9.0, Rgba::u8(239, 68, 68, 0.85));
        }
        let col = r.ink(white(if on { 1.0 } else { 0.60 }));
        r.draw_line(dx - 3.2, dy - 3.2, dx + 3.2, dy + 3.2, 1.6, col);
        r.draw_line(dx + 3.2, dy - 3.2, dx - 3.2, dy + 3.2, 1.6, col);
        self.widgets.push(HitItem { rect: del, action: WidgetAction::Look(LookAct::Delete(i)) });
    }

    /// The card that saves the look in use (dim while it is saved as it is).
    fn look_add_card(&mut self, r: &mut NativeRenderer, c: &Rows, rect: RectF, dim: bool, tr: &Strings) {
        let hov = !dim && rect.contains(self.mouse_x, self.mouse_y);
        let a = if dim { 0.38 } else { 0.92 };
        r.fill_rounded_rect(rect.x, rect.y, rect.w, rect.h, 13.0, white(if hov { 0.16 } else { 0.05 }));
        r.draw_rounded_rect(rect.x, rect.y, rect.w, rect.h, 13.0, 1.0, white(a * 0.30));
        let (cx, cy, col) = (rect.x + rect.w * 0.5, rect.y + 22.0, r.ink(white(a)));
        r.draw_line(cx - 6.0, cy, cx + 6.0, cy, 1.8, col);
        r.draw_line(cx, cy - 6.0, cx, cy + 6.0, 1.8, col);
        let (ty, size) = (rect.y + 36.0, 11.0 * c.fscale);
        r.draw_text(tr.look_add, rect.x, ty, rect.w, 20.0, c.family, size, 600, white(a), TextAlign::Center, c.crisp);
        self.widgets.push(HitItem { rect, action: WidgetAction::Look(LookAct::Add) });
    }

    /// The Top Bar's pills as they are placed (left side, middle, right side), to drag into
    /// another order or side; hidden ones are dim. The one held follows the cursor while the
    /// others slide aside to show where it goes.
    fn row_order(&mut self, r: &mut NativeRenderer, c: &Rows, y: f32, lang: Lang) -> f32 {
        let groups = self.bar_groups_shown();
        let lines = |z: usize| if z == 1 { 1 } else { groups[z].len().div_ceil(ORDER_PER_LINE).max(1) };
        let side_h = |z: usize| ORDER_SIDE_HEAD + lines(z) as f32 * ORDER_LINE_H;
        let h = 46.0 + side_h(0) + side_h(1) + side_h(2) + 4.0;
        if c.hidden(y, h) {
            self.order_anim = [None; BAR_PILLS.len()];
            return y + h + ROW_GAP;
        }
        let tr = i18n::tr(lang);
        self.row_card(r, c, y, h, tr.order_title, tr.order_sub, c.w - 24.0);
        let (x0, w) = (c.x + 10.0, c.w - 20.0);
        let slot = w / ORDER_PER_LINE as f32;
        let (cw, ch) = (slot - 5.0, ORDER_LINE_H - 5.0);
        let held = self.order_drag;
        // The Island stays in the middle of the one long bubble.
        let locked = self.config.bar_style == "one";
        let now = Instant::now();
        let dt = self.order_anim_at.map_or(0.0, |t| now.duration_since(t).as_secs_f32()).min(0.05);
        let k = 1.0 - (-dt * ORDER_SPRING).exp();
        let mut sliding = false;
        let mut zy = y + 46.0;
        for z in 0..3 {
            let size = 10.0 * c.fscale;
            let name = [tr.order_left, tr.order_middle, tr.order_right][z];
            r.draw_text(name, x0 + 2.0, zy, w, ORDER_SIDE_HEAD - 2.0, c.family, size, 600, white(0.55), TextAlign::Left, c.crisp);
            let strip = RectF { x: x0, y: zy + ORDER_SIDE_HEAD, w, h: lines(z) as f32 * ORDER_LINE_H };
            let a = if z == 1 && locked { 0.02 } else { 0.045 };
            r.fill_rounded_rect(strip.x - 3.0, strip.y - 3.0, strip.w + 6.0, strip.h + 1.0, 14.0, white(a));
            self.order_zones[z] = strip;
            for (i, &pill) in groups[z].iter().enumerate() {
                // Relative to the row, so scrolling the page doesn't slide them.
                let to = (
                    strip.x - c.x + (i % ORDER_PER_LINE) as f32 * slot + 2.5,
                    strip.y - y + (i / ORDER_PER_LINE) as f32 * ORDER_LINE_H,
                );
                let (px, py) = match self.order_anim[pill] {
                    Some((ax, ay)) => {
                        let step = |a: f32, b: f32| if (b - a).abs() < 0.3 { b } else { a + (b - a) * k };
                        (step(ax, to.0), step(ay, to.1))
                    }
                    None => to,
                };
                sliding |= (px, py) != to;
                self.order_anim[pill] = Some((px, py));
                if held != Some(pill) {
                    let fixed = locked && pill == P_MUSIC;
                    let rect = RectF { x: c.x + px, y: y + py, w: cw, h: ch };
                    self.order_chip(r, c, pill, rect, tr.order_names[pill], fixed);
                }
            }
            zy += side_h(z);
        }
        // The one held is over the others, under the cursor; let go, it slides into its place.
        if let Some(pill) = held {
            let hx = (self.mouse_x - cw * 0.5).clamp(x0, x0 + w - cw);
            let hy = (self.mouse_y - ch * 0.5).clamp(y + 46.0, y + h - ch - 4.0);
            self.order_anim[pill] = Some((hx - c.x, hy - y));
            self.order_chip(r, c, pill, RectF { x: hx, y: hy, w: cw, h: ch }, tr.order_names[pill], false);
        }
        if sliding {
            self.order_anim_at = Some(now);
            self.draw_again = true;
        } else {
            self.order_anim_at = None;
        }
        y + h + ROW_GAP
    }

    /// One pill of the order row (`fixed`: it can't be moved now).
    fn order_chip(&mut self, r: &mut NativeRenderer, c: &Rows, pill: usize, rect: RectF, name: &str, fixed: bool) {
        let cfg = &self.config;
        let shown = [
            cfg.show_tray,
            cfg.show_bluetooth,
            cfg.show_wifi,
            cfg.show_battery,
            cfg.show_date,
            cfg.show_clock,
            cfg.show_kbd_lang,
            cfg.show_recycle_bin,
            cfg.show_sys_stats,
            cfg.show_sys_stats,
            cfg.show_sys_stats,
            cfg.show_privacy_dots,
            cfg.show_active_window,
            !fixed,
            cfg.check_updates,
        ][pill];
        let hov = !fixed && self.order_drag.is_none() && rect.contains(self.mouse_x, self.mouse_y);
        let fill = match (self.order_drag == Some(pill), hov) {
            // Solid, so the one it passes over doesn't show through; dark enough for any ink.
            (true, _) => Rgba::new(c.accent.r * 0.55, c.accent.g * 0.55, c.accent.b * 0.55, 1.0),
            (false, true) => white(0.18),
            (false, false) => white(0.10),
        };
        r.fill_rounded_rect(rect.x, rect.y, rect.w, rect.h, 12.0, fill);
        let ink = white(if shown { 1.0 } else { 0.32 });
        let (cx, cy) = (rect.x + rect.w * 0.5, rect.y + 16.0);
        match pill {
            0 => {
                let col = r.ink(ink);
                r.draw_polyline(&[(cx - 4.5, cy - 2.0), (cx, cy + 2.5), (cx + 4.5, cy - 2.0)], 1.8, col);
            }
            1 => draw_bt_icon(r, cx, cy, 0.85, ink),
            2 => draw_wifi_icon(r, cx, cy + 6.3, 0.85, 4, ink, ink),
            3 => {
                // Its outline alone: the real one changes colour with the charge.
                let col = r.ink(ink);
                r.draw_rounded_rect(cx - 9.5, cy - 5.0, 17.0, 10.0, 3.0, 1.2, col);
                r.fill_rounded_rect(cx - 7.0, cy - 2.5, 9.0, 5.0, 1.2, col);
                r.fill_rounded_rect(cx + 8.6, cy - 2.0, 1.6, 4.0, 0.8, col);
            }
            7 => draw_trash_icon(r, cx, cy, 1.0, ink),
            P_DOTS => {
                r.fill_circle(cx - 5.5, cy, 3.6, Rgba::u8(34, 197, 94, ink.a));
                r.fill_circle(cx + 5.5, cy, 3.6, Rgba::u8(251, 146, 60, ink.a));
            }
            P_TITLE => {
                // A window
                let col = r.ink(ink);
                r.draw_rounded_rect(cx - 9.0, cy - 6.5, 18.0, 13.0, 2.5, 1.3, col);
                r.draw_line(cx - 9.0, cy - 3.0, cx + 9.0, cy - 3.0, 1.3, col);
            }
            P_UPDATE => draw_update_icon(r, cx, cy, 1.0, r.ink(ink)),
            P_MUSIC => {
                // A note
                let col = r.ink(ink);
                r.fill_circle(cx - 3.0, cy + 4.0, 3.2, col);
                r.draw_line(cx - 0.2, cy + 4.0, cx - 0.2, cy - 7.0, 1.5, col);
                r.draw_line(cx - 0.2, cy - 7.0, cx + 5.0, cy - 4.5, 1.5, col);
            }
            _ => {
                let text = match pill {
                    4 => "31-12",
                    5 => "12:00",
                    6 => "ENG",
                    P_RAM => "RAM",
                    P_CPU => "CPU",
                    _ => "GPU",
                };
                let size = 11.5 * c.fscale;
                r.draw_text(text, rect.x, cy - 9.0, rect.w, 18.0, c.family, size, 700, ink, TextAlign::Center, c.crisp);
            }
        }
        let (size, col) = (9.5 * c.fscale, white(ink.a * 0.78));
        r.draw_text(name, rect.x, rect.y + 27.0, rect.w, 15.0, c.family, size, 600, col, TextAlign::Center, c.crisp);
        if !fixed {
            self.widgets.push(HitItem { rect, action: WidgetAction::BarOrderDrag(pill) });
        }
    }

    fn row_presets(&mut self, r: &mut NativeRenderer, c: &Rows, y: f32, lang: Lang) -> f32 {
        let tr = i18n::tr(lang);
        // Two lines of four
        const PER_LINE: usize = 4;
        let (pill_h, gap) = (34.0, 6.0);
        let h = pill_h * 2.0 + gap;
        if !c.hidden(y, h) {
            let w = (c.w - gap * 3.0) / PER_LINE as f32;
            for (i, (id, label)) in glass_names(tr).into_iter().enumerate() {
                let (col, line) = ((i % PER_LINE) as f32, (i / PER_LINE) as f32);
                let rect = RectF {
                    x: c.x + col * (w + gap),
                    y: y + line * (pill_h + gap),
                    w,
                    h: pill_h,
                };
                let active = self.config.glass_preset == id;
                self.pill(r, c, rect, label, active, WidgetAction::SetGlassPreset(id));
            }
        }
        y + h + ROW_GAP
    }

    #[allow(clippy::too_many_arguments)]
    fn row_toggle(
        &mut self,
        r: &mut NativeRenderer,
        c: &Rows,
        y: f32,
        title: &str,
        sub: &str,
        on: bool,
        action: WidgetAction,
    ) -> f32 {
        self.row_toggle_open(r, c, y, title, sub, on, action, None)
    }

    /// A switch, and left of it the button choosing how pill `open`'s popup opens (Top Bar).
    #[allow(clippy::too_many_arguments)]
    fn row_toggle_open(
        &mut self,
        r: &mut NativeRenderer,
        c: &Rows,
        y: f32,
        title: &str,
        sub: &str,
        on: bool,
        action: WidgetAction,
        open: Option<&'static str>,
    ) -> f32 {
        if !c.hidden(y, ROW_H) {
            let btn_w = open.map_or(0.0, |key| self.open_btn(r, c, c.x + c.w - 58.0, y, key));
            self.row_card(r, c, y, ROW_H, title, sub, c.w - 74.0 - btn_w);
            self.switch(r, c, y, on, action);
        }
        y + ROW_H + ROW_GAP
    }

    fn switch(&mut self, r: &mut NativeRenderer, c: &Rows, y: f32, on: bool, action: WidgetAction) {
        let sw = RectF { x: c.x + c.w - 50.0, y: y + 13.0, w: 38.0, h: 22.0 };
        r.fill_rounded_rect(sw.x, sw.y, sw.w, sw.h, 11.0, if on { c.accent } else { white(0.22) });
        // A white accent would hide a white knob.
        let knob = if on && c.accent.r.min(c.accent.g).min(c.accent.b) > 0.9 {
            Rgba::new(0.12, 0.13, 0.16, 0.95)
        } else {
            white(0.98)
        };
        r.fill_circle(sw.x + if on { 27.0 } else { 11.0 }, sw.y + 11.0, 8.5, knob);
        self.widgets.push(HitItem { rect: sw, action });
    }

    /// Looking for a newer version: the switch, and a button to look (or update) now.
    fn row_updates(&mut self, r: &mut NativeRenderer, c: &Rows, y: f32, lang: Lang) -> f32 {
        use crate::update::{Look, MINE};
        if !c.hidden(y, ROW_H) {
            let tr = i18n::tr(lang);
            let on = self.config.check_updates;
            let offer = self.update_offer().cloned();
            let sub = match (&offer, self.update.look, lang) {
                (Some(o), ..) if o.step != Step::Waits => update_label(lang, o),
                (Some(o), _, Lang::Vi) => format!("Có bản {} · đang dùng {MINE}", o.version),
                (Some(o), _, Lang::Zh) => format!("新版本 {} · 当前 {MINE}", o.version),
                (Some(o), _, Lang::En) => format!("Version {} is out · you have {MINE}", o.version),
                (_, Look::Asking, Lang::Vi) => "Đang kiểm tra…".to_string(),
                (_, Look::Asking, Lang::Zh) => "正在检查…".to_string(),
                (_, Look::Asking, Lang::En) => "Checking…".to_string(),
                (_, Look::Newest, Lang::Vi) => format!("{MINE} là bản mới nhất"),
                (_, Look::Newest, Lang::Zh) => format!("{MINE} 已是最新版本"),
                (_, Look::Newest, Lang::En) => format!("{MINE} is the newest version"),
                (_, Look::NoAnswer, Lang::Vi) => "Không kết nối được GitHub".to_string(),
                (_, Look::NoAnswer, Lang::Zh) => "无法连接 GitHub".to_string(),
                (_, Look::NoAnswer, Lang::En) => "GitHub can't be reached".to_string(),
                (_, Look::None, Lang::Vi) => format!("Đang dùng {MINE} · mỗi ngày một lần"),
                (_, Look::None, Lang::Zh) => format!("当前 {MINE} · 每天一次"),
                (_, Look::None, Lang::En) => format!("You have {MINE} · once a day"),
            };
            let btn = match &offer {
                Some(o) if matches!(o.step, Step::Comes(_) | Step::Opens) => None,
                Some(_) => Some((tr.updates_now, true, UpdateAct::Now)),
                None => Some((tr.updates_check, false, UpdateAct::Check)),
            };
            let btn_w = btn.map_or(0.0, |(label, ..)| r.measure_text_width(label, c.family, 11.0 * c.fscale, 700) + 20.0);
            self.row_card(r, c, y, ROW_H, tr.updates_title, &sub, c.w - 82.0 - btn_w);
            if let Some((label, strong, act)) = btn {
                let rect = RectF { x: c.x + c.w - 58.0 - btn_w, y: y + 12.0, w: btn_w, h: 24.0 };
                self.pill(r, c, rect, label, strong, WidgetAction::Update(act));
            }
            self.switch(r, c, y, on, WidgetAction::Update(UpdateAct::Auto));
        }
        y + ROW_H + ROW_GAP
    }

    /// Slider (`(id, value, min, max)`) with a box to type the number in.
    #[allow(clippy::too_many_arguments)]
    fn row_slider(
        &mut self,
        r: &mut NativeRenderer,
        c: &Rows,
        y: f32,
        title: &str,
        sub: &str,
        (id, val, min, max): (SliderId, f32, f32, f32),
        field: FieldId,
        unit: &str,
    ) -> f32 {
        if !c.hidden(y, ROW_H) {
            self.row_card(r, c, y, ROW_H, title, sub, c.w - 212.0);
            let track = RectF { x: c.x + c.w - 194.0, y: y + 14.0, w: 106.0, h: 20.0 };
            let ratio = ((val - min) / (max - min).max(0.001)).clamp(0.0, 1.0);
            draw_slider(r, track, ratio, c.accent);
            self.widgets.push(HitItem {
                rect: track,
                action: WidgetAction::DragSlider { id, min, max },
            });
            self.field_box(r, c, y + 11.0, field, unit);
        }
        y + ROW_H + ROW_GAP
    }

    /// Colour: ready-made dots, a strip with every hue, a box for the exact hex code, and a plane
    /// with every shade of the hue that opens under them.
    #[allow(clippy::too_many_arguments)]
    fn row_color(
        &mut self,
        r: &mut NativeRenderer,
        c: &Rows,
        y: f32,
        title: &str,
        sub: &str,
        palette: &[&'static str],
        (hue_id, sat): (SliderId, f32),
        field: FieldId,
        pick: fn(&'static str) -> WidgetAction,
    ) -> f32 {
        let open = self.shades_open == Some(field);
        let h = COLOR_ROW_H + if open { SHADES_H + 14.0 } else { 0.0 };
        if open {
            self.reveal_row(c, y, h);
        }
        if !c.hidden(y, h) {
            let tr = i18n::tr(Lang::from_code(&self.config.language));
            let pw = r.measure_text_width(tr.shades, c.family, 11.0 * c.fscale, 600) + 34.0;
            self.row_card(r, c, y, h, title, sub, c.w - 124.0 - pw);
            let more = RectF { x: c.x + c.w - 96.0 - pw, y: y + 12.0, w: pw, h: 24.0 };
            self.drop_pill(r, c, more, tr.shades, c.family, open, WidgetAction::ToggleShades(field));
            self.color_box(r, c, y + 11.0, field);
            let cur = self.read_field_text(field);
            let mid = y + 59.0;
            for (i, hex) in palette.iter().enumerate() {
                let dx = c.x + 22.0 + i as f32 * 24.0;
                r.fill_circle(dx, mid, 8.0, Rgba::from_hex(hex, 1.0));
                if cur.eq_ignore_ascii_case(hex) {
                    r.draw_circle(dx, mid, 10.5, 1.6, white(0.95));
                }
                self.widgets.push(HitItem {
                    rect: RectF { x: dx - 12.0, y: mid - 12.0, w: 24.0, h: 24.0 },
                    action: pick(hex),
                });
            }
            let sx = c.x + 22.0 + palette.len() as f32 * 24.0 + 4.0;
            let strip = RectF { x: sx, y: mid - 11.0, w: c.x + c.w - 18.0 - sx, h: 22.0 };
            r.draw_hue_strip(strip.x, mid - 4.0, strip.w, 8.0, if open { 1.0 } else { sat });
            let [hue, cur_sat, val] = self.hsv_in(field);
            let cur = Rgba::from_hex(&cur, 1.0);
            let pure = hsv_rgba([hue, 1.0, 1.0]);
            let knob = |r: &NativeRenderer, x: f32, y: f32, col: Rgba| {
                r.fill_circle(x, y, 8.0, Rgba::new(0.97, 0.97, 0.97, 1.0));
                r.fill_circle(x, y, 6.0, col);
            };
            if open || cur_sat >= 0.04 {
                knob(r, strip.x + strip.w * hue / 360.0, mid, if open { pure } else { cur });
            }
            self.widgets.push(HitItem {
                rect: strip,
                action: WidgetAction::DragSlider {
                    id: hue_id,
                    min: 0.0,
                    max: 360.0,
                },
            });
            if open {
                let p = RectF { x: c.x + 14.0, y: y + COLOR_ROW_H, w: c.w - 28.0, h: SHADES_H };
                self.shades_rect = p;
                r.draw_shade_plane(p.x, p.y, p.w, p.h, 10.0, pure);
                // The knob stays whole at the edges.
                let (kx, ky) = (p.x + p.w * cur_sat, p.y + p.h * (1.0 - val));
                knob(r, kx.clamp(p.x + 6.0, p.x + p.w - 6.0), ky.clamp(p.y + 6.0, p.y + p.h - 6.0), cur);
                let action = WidgetAction::DragSlider { id: SliderId::Shade, min: 0.0, max: 1.0 };
                self.widgets.push(HitItem { rect: p, action });
            }
        }
        y + h + ROW_GAP
    }

    /// Frame of a text box, which a click puts the cursor in. Whether the cursor is there.
    fn field_frame(&mut self, r: &mut NativeRenderer, c: &Rows, rect: RectF, field: FieldId) -> bool {
        let focused = self.focused_field == Some(field);
        let hov = rect.contains(self.mouse_x, self.mouse_y);
        let (fill, rim) = if focused {
            (c.accent.with_alpha(0.18), c.accent.with_alpha(0.9))
        } else {
            (white(if hov { 0.16 } else { 0.11 }), white(0.22))
        };
        r.fill_rounded_rect(rect.x, rect.y, rect.w, rect.h, 8.0, fill);
        r.draw_rounded_rect(rect.x, rect.y, rect.w, rect.h, 8.0, 1.0, rim);
        self.widgets.push(HitItem { rect, action: WidgetAction::FocusField(field) });
        focused
    }

    /// What is being typed in the box, with its selection and blinking cursor. It scrolls to keep
    /// the cursor in sight.
    fn edit_line(&mut self, r: &mut NativeRenderer, c: &Rows, area: RectF, size: f32, align: TextAlign) {
        let mut stops = r.caret_stops(self.edit.text(), c.family, size, 600);
        let (caret, end) = (stops[self.edit.caret_char()], stops[stops.len() - 1]);
        let spare = area.w - end - 1.5;
        let x = if align == TextAlign::Right && spare > 0.0 {
            area.x + spare
        } else {
            area.x - (caret - area.w + 2.0).max(0.0)
        };
        let x = x.round();
        for s in &mut stops {
            *s += x;
        }
        let mid = area.y + area.h * 0.5;
        r.push_rect_clip(area.x - 1.0, area.y, area.w + 3.0, area.h);
        let sel = self.edit.selection_chars();
        if !sel.is_empty() {
            let (from, to) = (stops[sel.start], stops[sel.end]);
            r.fill_rounded_rect(from - 1.0, mid - 8.5, to - from + 2.0, 17.0, 3.0, c.accent.with_alpha(0.50));
        }
        let col = white(0.98);
        r.draw_text(self.edit.text(), x, area.y, end + 8.0, area.h, c.family, size, 600, col, TextAlign::Left, c.crisp);
        if self.edit_at.elapsed().as_millis() % 1000 < 500 {
            let cx = x + caret + 0.5;
            r.draw_line(cx, mid - 7.5, cx, mid + 7.5, 1.4, r.ink(col));
        }
        r.pop_rect_clip();
        self.edit_stops = stops;
    }

    /// Box with a colour's hex code at the row's right end; only the digits are typed.
    fn color_box(&mut self, r: &mut NativeRenderer, c: &Rows, y: f32, field: FieldId) {
        let rect = RectF { x: c.x + c.w - 90.0, y, w: 80.0, h: 26.0 };
        let focused = self.field_frame(r, c, rect, field);
        let size = 11.5 * c.fscale.min(1.1);
        let hash_w = r.measure_text_width("#", c.family, size, 600).ceil();
        let (x, w) = (rect.x + 9.0, rect.w - 16.0);
        let digits = RectF { x: x + hash_w + 1.0, w: w - hash_w - 1.0, ..rect };
        r.draw_text("#", x, y, hash_w + 4.0, rect.h, c.family, size, 600, white(0.55), TextAlign::Left, c.crisp);
        if focused {
            self.edit_line(r, c, digits, size, TextAlign::Left);
        } else {
            let text = self.read_field_text(field);
            let (text, col) = (text.trim_start_matches('#'), white(0.98));
            r.draw_text(text, digits.x, y, digits.w, rect.h, c.family, size, 600, col, TextAlign::Left, c.crisp);
        }
    }

    /// Box with a number and its unit at the row's right end.
    fn field_box(&mut self, r: &mut NativeRenderer, c: &Rows, y: f32, field: FieldId, unit: &str) {
        let rect = RectF { x: c.x + c.w - 80.0, y, w: 70.0, h: 26.0 };
        let focused = self.field_frame(r, c, rect, field);
        let unit_w = if unit.is_empty() { 0.0 } else { 20.0 };
        let number = RectF { x: rect.x + 8.0, w: rect.w - 16.0 - unit_w, ..rect };
        let size = 12.0 * c.fscale;
        if focused {
            self.edit_line(r, c, number, size, TextAlign::Right);
        } else {
            let (text, col) = (self.read_field_text(field), white(0.98));
            r.draw_text(&text, number.x, y, number.w, rect.h, c.family, size, 600, col, TextAlign::Right, c.crisp);
        }
        let (x, size) = (rect.x + rect.w - unit_w - 6.0, 10.5 * c.fscale);
        r.draw_text(unit, x, y, unit_w, rect.h, c.family, size, 600, white(0.56), TextAlign::Right, c.crisp);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_colours_are_normalized() {
        assert_eq!(normalize_hex("#FDE68A").as_deref(), Some("#fde68a"));
        assert_eq!(normalize_hex(" fff ").as_deref(), Some("#ffffff"));
        for bad in ["", "#12", "#12345", "red", "#1234567", "12345g"] {
            assert_eq!(normalize_hex(bad), None, "{bad}");
        }
    }

    #[test]
    fn colours_from_the_web_are_read() {
        for text in ["#40A1FF", "40a1ff", "0x40A1FF", "#40A1FFCC", " rgb(64, 161, 255)", "rgba(64,161,255,0.5)", "64 161 255"] {
            assert_eq!(parse_color(text).as_deref(), Some("#40a1ff"), "{text}");
        }
        assert_eq!(parse_color("#fff").as_deref(), Some("#ffffff"));
        assert_eq!(parse_color("hsl(0, 100%, 50%)").as_deref(), Some("#ff0000"));
        assert_eq!(parse_color("hsl(120, 100%, 25%)").as_deref(), Some("#008000"));
        for bad in ["", "#fffff", "hello", "ch\u{1eef}", "rgb(1, 2)", "rgb(300, 0, 0)"] {
            assert_eq!(parse_color(bad), None, "{bad}");
        }
    }

    #[test]
    fn every_colour_survives_hue_and_shade() {
        assert_eq!(hex_of(hsv_rgba([120.0, 1.0, 1.0])), "#00ff00");
        assert_eq!(hex_of(hsv_rgba([240.0, 1.0, 0.5])), "#000080");
        for rgb in (0..0x1000000u32).step_by(4099) {
            let hex = format!("#{rgb:06x}");
            assert_eq!(hex_of(hsv_rgba(hsv_of(Rgba::from_hex(&hex, 1.0)))), hex);
        }
    }

    #[test]
    fn fonts_are_found_by_name() {
        let named = |n: &str| FontFamily { name: n.to_string(), viet: true };
        let mut f = FontList::default();
        f.load(vec![named("Verdana"), named("Inter"), named("arial")], "Verdana");
        let names: Vec<&str> = f.all.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["Segoe UI Variable Text", "Inter", "Plus Jakarta Sans", "arial", "Verdana"]);
        f.search("VER");
        assert_eq!(f.shown, [4]);
        f.search("nothing");
        assert_eq!((f.shown.len(), f.max_scroll()), (0, 0.0));
    }
}
