//! Settings panel ("Studio"): a header, the tabs and one scrolling list of rows per tab.

use super::*;
use crate::look::{self, Look};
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
/// Order row: pills on one line (more than that go on the next), and the height of a line.
const ORDER_PER_LINE: usize = 8;
const ORDER_LINE_H: f32 = 51.0;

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

/// `#rrggbb` of the fully bright colour with this hue (0..360).
fn hue_hex(hue: f32, sat: f32) -> String {
    format!("#{:06x}", hue_rgba(hue, sat).rgb_key())
}

fn hue_rgba(hue: f32, sat: f32) -> Rgba {
    let h = hue.rem_euclid(360.0) / 60.0;
    let channel = |n: f32| {
        let k = (n + h) % 6.0;
        1.0 - sat * k.min(4.0 - k).clamp(0.0, 1.0)
    };
    Rgba::new(channel(5.0), channel(3.0), channel(1.0), 1.0)
}

/// Hue (0..360) of a colour, `None` for white and greys.
fn hue_of(c: Rgba) -> Option<f32> {
    let max = c.r.max(c.g).max(c.b);
    let d = max - c.r.min(c.g).min(c.b);
    if d < 0.04 {
        return None;
    }
    let h = if max == c.r {
        (c.g - c.b) / d
    } else if max == c.g {
        (c.b - c.r) / d + 2.0
    } else {
        (c.r - c.g) / d + 4.0
    };
    Some((h * 60.0).rem_euclid(360.0))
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
    pub(super) fn apply_hue(&mut self, id: SliderId, hue: f32) {
        // The strip's right end is red again: stop just before it.
        let hue = hue.clamp(0.0, 359.0);
        match id {
            SliderId::TextHue => self.config.text_color = hue_hex(hue, TEXT_SAT),
            SliderId::ToneHue => self.config.tone_color = hue_hex(hue, ACCENT_SAT),
            _ => self.config.accent_color = hue_hex(hue, ACCENT_SAT),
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
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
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
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub fn look_copied(&mut self) {
        self.look_note = Some(LookNote::Copied);
        self.dirty = true;
    }

    /// The pill held in the order row follows the cursor; the bar is rearranged as soon as it is
    /// over another place.
    pub(super) fn drag_bar_pill(&mut self, x: f32, y: f32) {
        if let Some(pill) = self.order_drag {
            let s = self.order_strip;
            let lines = crate::config::BAR_PILLS.len().div_ceil(ORDER_PER_LINE);
            let col = ((x - s.x) / s.w.max(1.0) * ORDER_PER_LINE as f32).max(0.0) as usize;
            let line = ((y - s.y) / ORDER_LINE_H).max(0.0) as usize;
            let to = line.min(lines - 1) * ORDER_PER_LINE + col.min(ORDER_PER_LINE - 1);
            self.order_moved |= self.config.move_bar_pill(pill, to);
            self.dirty = true;
        }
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
        for item in &mut self.widgets[first_row..] {
            let y0 = item.rect.y.max(view_y);
            item.rect.h = (item.rect.y + item.rect.h).min(view_y + view_h) - y0;
            item.rect.y = y0;
        }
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

        // A floating island only: the Top Bar is docked, so none of this applies to it.
        if !self.bar_mode {
            let pos = self.config.dock_position.clone();
            let pill = |label, id: &'static str| (label, pos == id, WidgetAction::SetDockPosition(id));
            let pills = [
                pill(tr.align_taskbar, "taskbar-left"),
                pill(tr.align_center, "top-center"),
                pill(tr.align_left, "top-left"),
                pill(tr.align_right, "top-right"),
            ];
            y = self.row_pills(r, c, y, tr.align_title, tr.align_sub, &pills);
            let on = self.config.auto_hide_edge;
            let act = WidgetAction::ToggleAutoHideEdge;
            y = self.row_toggle(r, c, y, tr.auto_hide_edge_title, tr.auto_hide_edge_sub, on, act);
            let on = self.config.magnetic_snap;
            let act = toggle(|c| &mut c.magnetic_snap);
            y = self.row_toggle(r, c, y, tr.magnetic_snap_title, tr.magnetic_snap_sub, on, act);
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
        y = self.row_fonts(r, c, y, tr.font_family_title, tr.font_family_sub);
        let pct = (self.config.font_scale * 100.0).round();
        let sub = i18n::font_scale_sub(lang, pct);
        let s = (SliderId::FontScale, pct, 85.0, 135.0);
        y = self.row_slider(r, c, y, tr.font_scale_title, &sub, s, FieldId::FontScale, "%");
        let fw = self.config.font_weight;
        let sub = i18n::font_weight_sub(lang, fw);
        let s = (SliderId::FontWeight, fw as f32, 400.0, 700.0);
        y = self.row_slider(r, c, y, tr.font_weight_title, &sub, s, FieldId::FontWeight, "");
        let on = self.config.font_sharpness == "crisp";
        let act = WidgetAction::SetFontSharpness(if on { "smooth" } else { "crisp" });
        y = self.row_toggle(r, c, y, tr.text_shadow_title, tr.text_shadow_sub, on, act);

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
            y = self.row_pills(r, c, y, tr.date_title, tr.date_sub, &pills);
        }

        let on = self.config.show_sys_stats;
        y = self.row_toggle(r, c, y, tr.sys_stats_title, tr.sys_stats_sub, on, toggle(|c| &mut c.show_sys_stats));
        if bar {
            let on = self.config.show_active_window;
            let act = toggle(|c| &mut c.show_active_window);
            y = self.row_toggle(r, c, y, tr.active_title, tr.active_sub, on, act);
        }
        let on = self.config.show_battery;
        y = self.row_toggle(r, c, y, tr.battery_title, tr.battery_sub, on, toggle(|c| &mut c.show_battery));
        if bar {
            let on = self.config.show_wifi;
            y = self.row_toggle(r, c, y, tr.wifi_title, tr.wifi_sub, on, toggle(|c| &mut c.show_wifi));
            let on = self.config.show_bluetooth;
            y = self.row_toggle(r, c, y, tr.bt_title, tr.bt_sub, on, toggle(|c| &mut c.show_bluetooth));
            let on = self.config.show_kbd_lang;
            y = self.row_toggle(r, c, y, tr.kbd_title, tr.kbd_sub, on, toggle(|c| &mut c.show_kbd_lang));
            let on = self.config.show_recycle_bin;
            y = self.row_toggle(r, c, y, tr.bin_title, tr.bin_sub, on, toggle(|c| &mut c.show_recycle_bin));
            let on = self.config.show_tray;
            y = self.row_toggle(r, c, y, tr.tray_title, tr.tray_sub, on, toggle(|c| &mut c.show_tray));
        }
        let on = self.config.show_privacy_dots;
        let act = toggle(|c| &mut c.show_privacy_dots);
        self.row_toggle(r, c, y, tr.privacy_dots_title, tr.privacy_dots_sub, on, act)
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
        if cfg!(target_os = "windows") {
            let on = self.config.find_covers;
            y = self.row_toggle(r, c, y, tr.find_covers_title, tr.find_covers_sub, on, toggle(|c| &mut c.find_covers));
        }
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
            self.pill(r, c, rect, tr.auto, auto, WidgetAction::SetTargetFpsAuto, None);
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

    /// One choice button; `font` = written in another font than the panel's.
    #[allow(clippy::too_many_arguments)]
    fn pill(
        &mut self,
        r: &mut NativeRenderer,
        c: &Rows,
        rect: RectF,
        label: &str,
        active: bool,
        action: WidgetAction,
        font: Option<&str>,
    ) {
        let hov = rect.contains(self.mouse_x, self.mouse_y);
        // The chosen one is filled with the accent, its text black or white, whichever reads better.
        let fill = match (active, hov) {
            (true, _) => c.accent,
            (false, true) => white(0.18),
            (false, false) => white(0.10),
        };
        r.fill_rounded_rect(rect.x, rect.y, rect.w, rect.h, 12.0, fill);
        let on_accent = if c.accent.is_dark() {
            Rgba::new(0.97, 0.97, 0.97, 1.0)
        } else {
            Rgba::new(0.04, 0.06, 0.10, 1.0)
        };
        r.draw_text(
            label,
            rect.x,
            rect.y,
            rect.w,
            rect.h,
            font.unwrap_or(c.family),
            11.0 * c.fscale,
            if active { 700 } else { 600 },
            if active { on_accent } else { white(0.82) },
            TextAlign::Center,
            c.crisp,
        );
        self.widgets.push(HitItem { rect, action });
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
        if !c.hidden(y, ROW_H) {
            let widths: Vec<f32> = pills
                .iter()
                .map(|p| (r.measure_text_width(p.0, c.family, 11.0 * c.fscale, 600) + 18.0).max(34.0))
                .collect();
            let total = widths.iter().sum::<f32>() + pills.len().saturating_sub(1) as f32 * 5.0;
            self.row_card(r, c, y, ROW_H, title, sub, c.w - total - 30.0);
            let mut x = c.x + c.w - 10.0 - total;
            for ((label, active, action), w) in pills.iter().zip(widths) {
                let rect = RectF { x, y: y + 12.0, w, h: 24.0 };
                self.pill(r, c, rect, label, *active, action.clone(), None);
                x += w + 5.0;
            }
        }
        y + ROW_H + ROW_GAP
    }

    /// Fonts, each button written in its own font.
    fn row_fonts(&mut self, r: &mut NativeRenderer, c: &Rows, y: f32, title: &str, sub: &str) -> f32 {
        if !c.hidden(y, ROW_H) {
            // Segoe comes with Windows; Inter and Plus Jakarta Sans are embedded (SIL OFL).
            let fonts = [
                ("Segoe Var", "Segoe UI Variable Text"),
                ("Inter", "Inter"),
                ("Jakarta", "Plus Jakarta Sans"),
            ];
            let widths = fonts.map(|(l, f)| (r.measure_text_width(l, f, 11.0 * c.fscale, 600) + 20.0).max(56.0));
            let total = widths.iter().sum::<f32>() + 10.0;
            self.row_card(r, c, y, ROW_H, title, sub, c.w - total - 30.0);
            let mut x = c.x + c.w - 10.0 - total;
            for ((label, font), w) in fonts.into_iter().zip(widths) {
                let active = self.config.font_family.eq_ignore_ascii_case(font);
                let rect = RectF { x, y: y + 12.0, w, h: 24.0 };
                self.pill(r, c, rect, label, active, WidgetAction::SetFontFamily(font), Some(font));
                x += w + 5.0;
            }
        }
        y + ROW_H + ROW_GAP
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
        // Sharing needs the clipboard, which only the Windows app reads.
        let share = cfg!(target_os = "windows");
        let h = 46.0 + cards_h + 30.0 + if share { 40.0 } else { 4.0 };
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
            self.pill(r, c, RectF { x: right, y: y1, w: bw, h: 24.0 }, label, false, WidgetAction::Look(act), None);
            right -= gap;
        }
        let size = 11.0 * c.fscale;
        r.draw_text(text, x0, y1, right - x0, 24.0, c.family, size, 600, white(0.82), TextAlign::Left, c.crisp);

        if share {
            let y2 = y1 + 30.0;
            let copy_w = r.measure_text_width(tr.look_copy, c.family, size, 600) + 26.0;
            let paste_w = r.measure_text_width(tr.look_paste, c.family, size, 600) + 26.0;
            let copy = RectF { x: c.x + c.w - 12.0 - copy_w, y: y2, w: copy_w, h: 28.0 };
            let paste = RectF { x: copy.x - gap - paste_w, y: y2, w: paste_w, h: 28.0 };
            let field = RectF { x: x0, y: y2, w: paste.x - gap - x0, h: 28.0 };
            let focused = self.field_frame(r, c, field, FieldId::LookCode);
            let (text, a) = if focused {
                (self.edit_text(), 0.98)
            } else {
                (tr.look_code_hint.to_string(), 0.55)
            };
            let (fx, fw) = (field.x + 10.0, field.w - 20.0);
            r.draw_text(&text, fx, y2, fw, 28.0, c.family, size, 600, white(a), TextAlign::Left, c.crisp);
            self.pill(r, c, paste, tr.look_paste, false, WidgetAction::Look(LookAct::Paste), None);
            self.pill(r, c, copy, tr.look_copy, false, WidgetAction::Look(LookAct::Copy), None);
        }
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

    /// The Top Bar's right-side pills as they are placed, to drag into another order. Hidden ones
    /// are dim.
    fn row_order(&mut self, r: &mut NativeRenderer, c: &Rows, y: f32, lang: Lang) -> f32 {
        let lines = crate::config::BAR_PILLS.len().div_ceil(ORDER_PER_LINE) as f32;
        let h = 51.0 + lines * ORDER_LINE_H;
        if !c.hidden(y, h) {
            let tr = i18n::tr(lang);
            self.row_card(r, c, y, h, tr.order_title, tr.order_sub, c.w - 24.0);
            let order = self.config.bar_pill_order();
            self.order_strip = RectF { x: c.x + 10.0, y: y + 46.0, w: c.w - 20.0, h: lines * ORDER_LINE_H };
            let strip = self.order_strip;
            let slot = strip.w / ORDER_PER_LINE as f32;
            let (w, h) = (slot - 5.0, ORDER_LINE_H - 5.0);
            let held = self.order_drag;
            for (i, pill) in order.into_iter().enumerate() {
                if held != Some(pill) {
                    let x = strip.x + (i % ORDER_PER_LINE) as f32 * slot + 2.5;
                    let y = strip.y + (i / ORDER_PER_LINE) as f32 * ORDER_LINE_H;
                    self.order_chip(r, c, pill, RectF { x, y, w, h }, tr.order_names[pill]);
                }
            }
            // The one held is over the others, under the cursor.
            if let Some(pill) = held {
                let x = (self.mouse_x - w * 0.5).clamp(strip.x, strip.x + strip.w - w);
                let y = (self.mouse_y - h * 0.5).clamp(strip.y, strip.y + (lines - 1.0) * ORDER_LINE_H);
                self.order_chip(r, c, pill, RectF { x, y, w, h }, tr.order_names[pill]);
            }
        }
        y + h + ROW_GAP
    }

    fn order_chip(&mut self, r: &mut NativeRenderer, c: &Rows, pill: usize, rect: RectF, name: &str) {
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
        ][pill];
        let hov = self.order_drag.is_none() && rect.contains(self.mouse_x, self.mouse_y);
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
            7 => draw_trash_icon(r, cx, cy, ink),
            _ => {
                let (text, size) = (["31-12", "12:00", "ENG"][pill - 4], 11.5 * c.fscale);
                r.draw_text(text, rect.x, cy - 9.0, rect.w, 18.0, c.family, size, 700, ink, TextAlign::Center, c.crisp);
            }
        }
        let (size, col) = (9.5 * c.fscale, white(ink.a * 0.78));
        r.draw_text(name, rect.x, rect.y + 27.0, rect.w, 15.0, c.family, size, 600, col, TextAlign::Center, c.crisp);
        self.widgets.push(HitItem { rect, action: WidgetAction::BarOrderDrag(pill) });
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
                self.pill(r, c, rect, label, active, WidgetAction::SetGlassPreset(id), None);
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
        if !c.hidden(y, ROW_H) {
            self.row_card(r, c, y, ROW_H, title, sub, c.w - 74.0);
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

    /// Colour: ready-made dots, a strip with every hue, and a box for the exact hex code.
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
        if !c.hidden(y, COLOR_ROW_H) {
            self.row_card(r, c, y, COLOR_ROW_H, title, sub, c.w - 110.0);
            self.field_box(r, c, y + 11.0, field, "");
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
            const STEPS: usize = 40;
            let sw = strip.w / STEPS as f32;
            for i in 0..STEPS {
                let col = hue_rgba(i as f32 * 360.0 / STEPS as f32, sat);
                // Half a DIP over the next one, so no seam shows between two steps.
                r.fill_rounded_rect(strip.x + i as f32 * sw, mid - 4.0, sw + 0.5, 8.0, 0.0, col);
            }
            let cur = Rgba::from_hex(&cur, 1.0);
            if let Some(h) = hue_of(cur) {
                let tx = strip.x + strip.w * h / 360.0;
                r.fill_circle(tx, mid, 8.0, white(1.0));
                r.fill_circle(tx, mid, 6.0, cur);
            }
            self.widgets.push(HitItem {
                rect: strip,
                action: WidgetAction::DragSlider {
                    id: hue_id,
                    min: 0.0,
                    max: 360.0,
                },
            });
        }
        y + COLOR_ROW_H + ROW_GAP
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

    /// What is typed in the focused text box, with its blinking cursor.
    fn edit_text(&self) -> String {
        let ms = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();
        format!("{}{}", self.edit_buffer, if (ms / 500).is_multiple_of(2) { "|" } else { "" })
    }

    /// Text box at the row's right end: a number with its unit, or a hex colour.
    fn field_box(&mut self, r: &mut NativeRenderer, c: &Rows, y: f32, field: FieldId, unit: &str) {
        let rect = RectF { x: c.x + c.w - 80.0, y, w: 70.0, h: 26.0 };
        let text = if self.field_frame(r, c, rect, field) {
            self.edit_text()
        } else {
            self.read_field_text(field)
        };
        if matches!(field, FieldId::TextColor | FieldId::AccentColor | FieldId::ToneColor) {
            let (x, w, size) = (rect.x + 4.0, rect.w - 8.0, 11.0 * c.fscale.min(1.1));
            r.draw_text(&text, x, rect.y, w, rect.h, c.family, size, 600, white(0.98), TextAlign::Center, c.crisp);
        } else {
            let unit_w = if unit.is_empty() { 0.0 } else { 20.0 };
            let (x, w, size) = (rect.x + 8.0, rect.w - 16.0 - unit_w, 12.0 * c.fscale);
            r.draw_text(&text, x, rect.y, w, rect.h, c.family, size, 600, white(0.98), TextAlign::Right, c.crisp);
            let (x, size) = (rect.x + rect.w - unit_w - 6.0, 10.5 * c.fscale);
            r.draw_text(unit, x, rect.y, unit_w, rect.h, c.family, size, 600, white(0.56), TextAlign::Right, c.crisp);
        }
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
    fn hue_round_trips() {
        assert_eq!(hue_hex(0.0, 1.0), "#ff0000");
        assert_eq!(hue_hex(120.0, 1.0), "#00ff00");
        assert_eq!(hue_hex(240.0, 1.0), "#0000ff");
        for h in [10.0f32, 95.0, 200.0, 345.0] {
            let back = hue_of(Rgba::from_hex(&hue_hex(h, TEXT_SAT), 1.0)).unwrap();
            assert!((back - h).abs() < 2.0, "{h} -> {back}");
        }
        assert!(hue_of(Rgba::from_hex("#ffffff", 1.0)).is_none());
    }
}
