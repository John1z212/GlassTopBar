//! Saved looks: the colours, text and glass of the app as one set, and the code that carries one
//! to somebody else. Nothing here runs unless the user clicks in the settings panel.

use crate::config::{AppConfig, GLASS_PRESETS};
use serde::{Deserialize, Serialize};

/// How many looks the user can keep.
pub const MAX_SAVED: usize = 6;

const CODE_PREFIX: &str = "DYN1-";
const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Look {
    pub glass_preset: String,
    pub tone_color: String,
    pub tone_strength: f32,
    pub tone_light: f32,
    pub glass_opacity: f32,
    pub specular: f32,
    pub shadow: f32,
    pub art: f32,
    pub ambient_glow: bool,
    pub text_color: String,
    pub accent_color: String,
    pub font_family: String,
    pub font_weight: u16,
    pub text_shadow: bool,
    /// The soft rim in place of the shadow
    pub text_glow: bool,
}

impl Default for Look {
    fn default() -> Self {
        Self::of(&AppConfig::default())
    }
}

impl Look {
    pub fn of(c: &AppConfig) -> Self {
        Self {
            glass_preset: c.glass_preset.clone(),
            tone_color: c.tone_color.clone(),
            tone_strength: c.tone_strength,
            tone_light: c.tone_light,
            glass_opacity: c.glass_opacity,
            specular: c.specular_intensity,
            shadow: c.shadow_intensity,
            art: c.art_strength,
            ambient_glow: c.ambient_glow,
            text_color: c.text_color.clone(),
            accent_color: c.accent_color.clone(),
            font_family: c.font_family.clone(),
            font_weight: c.font_weight,
            text_shadow: c.font_sharpness != "smooth",
            text_glow: c.font_sharpness == "glow",
        }
    }

    /// Looks the same: the custom glass's colour counts only where that glass is used.
    pub fn matches(&self, other: &Self) -> bool {
        if self.glass_preset == "custom" {
            return self == other;
        }
        *self
            == Self {
                tone_color: self.tone_color.clone(),
                tone_strength: self.tone_strength,
                tone_light: self.tone_light,
                ..other.clone()
            }
    }

    pub fn apply(&self, c: &mut AppConfig) {
        // First, so the glass left behind keeps its own slider values.
        c.set_glass_preset(&self.glass_preset);
        if self.glass_preset == "custom" {
            c.tone_color = self.tone_color.clone();
            c.tone_strength = self.tone_strength.clamp(0.0, 1.0);
            c.tone_light = self.tone_light.clamp(0.0, 1.0);
        }
        c.glass_opacity = self.glass_opacity.clamp(0.20, 0.88);
        c.specular_intensity = self.specular.clamp(0.0, 1.0);
        c.shadow_intensity = self.shadow.clamp(0.0, 1.0);
        c.art_strength = self.art.clamp(0.0, 2.0);
        c.ambient_glow = self.ambient_glow;
        c.text_color = self.text_color.clone();
        c.accent_color = self.accent_color.clone();
        c.font_family = self.font_family.clone();
        c.font_weight = self.font_weight.clamp(400, 700);
        c.font_sharpness = match (self.text_shadow, self.text_glow) {
            (false, _) => "smooth",
            (true, false) => "crisp",
            (true, true) => "glow",
        }
        .to_string();
    }

    /// The look as one line of letters and digits to send to somebody.
    pub fn to_code(&self) -> String {
        let pct = |v: f32| ((v * 100.0).round() as i32).to_string();
        let hex = |s: &str| s.trim_start_matches('#').to_string();
        let fields = [
            self.glass_preset.clone(),
            hex(&self.tone_color),
            pct(self.tone_strength),
            pct(self.tone_light),
            pct(self.glass_opacity),
            pct(self.specular),
            pct(self.shadow),
            pct(self.art),
            u8::from(self.ambient_glow).to_string(),
            hex(&self.text_color),
            hex(&self.accent_color),
            self.font_family.replace('|', " "),
            self.font_weight.to_string(),
            (u8::from(self.text_shadow) + u8::from(self.text_glow)).to_string(),
            "end".to_string(),
        ];
        format!("{CODE_PREFIX}{}", encode(fields.join("|").as_bytes()))
    }

    /// Reads a code back, wherever it is in `text`. It comes from somebody else: anything
    /// unknown or out of range makes the whole code invalid.
    pub fn from_code(text: &str) -> Option<Self> {
        let code = &text[text.find(CODE_PREFIX)? + CODE_PREFIX.len()..];
        let len = code.bytes().take_while(|b| B64.contains(b)).count();
        if len > 400 {
            return None;
        }
        let raw = String::from_utf8(decode(&code.as_bytes()[..len])?).ok()?;
        let f: Vec<&str> = raw.split('|').collect();
        // The end mark: a code cut short is refused.
        if f.len() != 15 || f[14] != "end" {
            return None;
        }
        let pct = |s: &str, lo: i32, hi: i32| -> Option<f32> {
            let v = s.parse::<i32>().ok()?;
            (lo..=hi).contains(&v).then_some(v as f32 / 100.0)
        };
        let hex = |s: &str| -> Option<String> {
            (s.len() == 6 && s.bytes().all(|b| b.is_ascii_hexdigit())).then(|| format!("#{}", s.to_ascii_lowercase()))
        };
        let flag = |s: &str| match s {
            "0" => Some(false),
            "1" => Some(true),
            _ => None,
        };
        let font = f[11].trim();
        if font.is_empty() || font.chars().count() > 64 || font.chars().any(char::is_control) {
            return None;
        }
        Some(Self {
            glass_preset: GLASS_PRESETS.iter().find(|p| **p == f[0])?.to_string(),
            tone_color: hex(f[1])?,
            tone_strength: pct(f[2], 0, 100)?,
            tone_light: pct(f[3], 0, 100)?,
            glass_opacity: pct(f[4], 20, 88)?,
            specular: pct(f[5], 0, 100)?,
            shadow: pct(f[6], 0, 100)?,
            art: pct(f[7], 0, 200)?,
            ambient_glow: flag(f[8])?,
            text_color: hex(f[9])?,
            accent_color: hex(f[10])?,
            font_family: font.to_string(),
            font_weight: f[12].parse().ok().filter(|w| (400..=700).contains(w))?,
            text_shadow: f[13] == "2" || flag(f[13])?,
            text_glow: f[13] == "2",
        })
    }
}

fn encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len() * 4 / 3 + 3);
    for c in data.chunks(3) {
        let at = |i: usize| c.get(i).map_or(0, |b| u32::from(*b));
        let n = (at(0) << 16) | (at(1) << 8) | at(2);
        for i in 0..=c.len() {
            out.push(B64[(n >> (18 - 6 * i)) as usize & 63] as char);
        }
    }
    out
}

fn decode(code: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(code.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0);
    for b in code {
        acc = ((acc << 6) | B64.iter().position(|c| c == b)? as u32) & 0xFFFF;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_brings_the_look_back() {
        let mut c = AppConfig::default();
        c.set_glass_preset("custom");
        c.tone_color = "#12ab9f".to_string();
        c.art_strength = 1.5;
        c.font_sharpness = "glow".to_string();
        c.text_color = "#fde68a".to_string();
        c.font_family = "Phông chữ Đẹp".to_string();
        let look = Look::of(&c);
        let code = look.to_code();
        assert_eq!(Look::from_code(&code).as_ref(), Some(&look));
        // Inside a chat message
        assert_eq!(Look::from_code(&format!("Thử nè: {code}\nđẹp không?")), Some(look));
    }

    #[test]
    fn broken_codes_are_refused() {
        let code = Look::default().to_code();
        assert!(Look::from_code(&code[..code.len() - 4]).is_none());
        assert!(Look::from_code("hello").is_none());
        assert!(Look::from_code("DYN1-").is_none());
        assert!(Look::from_code(&format!("DYN1-{}", "A".repeat(5000))).is_none());
        let bad = Look { glass_preset: "nope".to_string(), ..Look::default() };
        assert!(Look::from_code(&bad.to_code()).is_none());
        let bad = Look { glass_opacity: 9.0, ..Look::default() };
        assert!(Look::from_code(&bad.to_code()).is_none());
    }

    #[test]
    fn the_custom_colour_counts_only_on_the_custom_glass() {
        let mut c = AppConfig { tone_color: "#112233".to_string(), ..AppConfig::default() };
        let pink = Look { glass_preset: "pink".to_string(), tone_color: "#abcdef".to_string(), ..Look::default() };
        pink.apply(&mut c);
        assert_eq!(c.tone_color, "#112233");
        assert!(pink.matches(&Look::of(&c)));
        c.accent_color = "#000000".to_string();
        assert!(!pink.matches(&Look::of(&c)));
        let custom = Look { glass_preset: "custom".to_string(), ..pink };
        custom.apply(&mut c);
        assert_eq!(c.tone_color, "#abcdef");
        c.tone_color = "#112233".to_string();
        assert!(!custom.matches(&Look::of(&c)));
    }

    #[test]
    fn applying_a_look_keeps_the_rest() {
        let mut c = AppConfig { glass_opacity: 0.30, font_scale: 1.2, ..AppConfig::default() };
        let mut look = Look::of(&c);
        look.glass_preset = "pink".to_string();
        look.glass_opacity = 0.7;
        look.apply(&mut c);
        assert_eq!(Look::of(&c), look);
        assert_eq!(c.font_scale, 1.2);
        // The glass left behind still has its own values.
        c.set_glass_preset("liquid");
        assert_eq!(c.glass_opacity, 0.30);
    }
}
