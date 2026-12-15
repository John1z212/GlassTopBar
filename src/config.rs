use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// A media app the user hid from the island (its session id and the name it was shown with).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HiddenMedia {
    pub id: String,
    pub name: String,
}

pub const GLASS_PRESETS: [&str; 8] = ["liquid", "crystal", "frosted", "smoked", "navy", "pink", "silver", "custom"];

/// The Top Bar's right-side pills, left to right as they are placed at first.
pub const BAR_PILLS: [&str; 8] = ["tray", "bluetooth", "wifi", "battery", "date", "clock", "keyboard", "bin"];

/// What the glass sliders were set to for one preset.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct GlassValues {
    pub opacity: f32,
    pub specular: f32,
    pub shadow: f32,
    #[serde(default = "full")]
    pub art: f32,
}

fn full() -> f32 {
    1.0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AppConfig {
    /// One of `GLASS_PRESETS`
    pub glass_preset: String,
    /// Glass colour of the "custom" preset.
    pub tone_color: String,         // hex color
    pub tone_strength: f32,         // 0.0..1.0 (0.0 = grey)
    pub tone_light: f32,            // 0.0..1.0 (dark..light)
    pub glass_opacity: f32,         // 0.20..0.88
    pub specular_intensity: f32,    // 0.0..1.0
    pub shadow_intensity: f32,      // 0.0..1.0 (0.0 = Off)
    /// How strongly the album art colours the glass, 0.0..2.0 (1.0 = normal).
    pub art_strength: f32,
    /// The four values above of the presets not in use now (each preset keeps its own).
    pub glass_saved: BTreeMap<String, GlassValues>,
    pub accent_color: String,       // hex color
    pub text_color: String,         // hex color of every white text and icon
    pub dock_position: String,      // "taskbar-left" | "top-center" | "top-left" | "top-right" | "custom"
    pub custom_x: i32,              // legacy primary-monitor DIP anchor X (-1 = unset)
    pub custom_y: i32,              // legacy primary-monitor DIP anchor Y (-1 = unset)
    pub custom_screen_x: Option<i32>, // multi-monitor virtual-screen physical anchor X (supports negative coords)
    pub custom_screen_y: Option<i32>, // multi-monitor virtual-screen physical anchor Y (supports negative coords)
    pub monitor_anchor_x: Option<i32>, // virtual-screen physical X identifying the target monitor for presets
    pub monitor_anchor_y: Option<i32>, // virtual-screen physical Y identifying the target monitor for presets
    pub scale: f32,                 // 0.85..1.25
    pub hover_to_open: bool,        // auto-expand on hover
    pub hover_open_delay_ms: u32,   // 0..1000
    pub instant_collapse: bool,     // collapse immediately when cursor leaves border
    pub auto_collapse_ms: u32,      // 0..12000 (used when instant_collapse is false)
    pub clock_24h: bool,
    pub show_clock: bool,
    /// Top Bar time pill: seconds too (off = the clock ticks once a minute).
    pub clock_seconds: bool,
    /// Top Bar date pill (it opens the calendar and the reminders).
    pub show_date: bool,
    pub date_format: String,        // "dmy" | "ymd" | "weekday"
    /// Top Bar: title of the window in front, and the Wi-Fi / Bluetooth / Recycle Bin / tray pills.
    pub show_active_window: bool,
    pub show_wifi: bool,
    pub show_bluetooth: bool,
    pub show_recycle_bin: bool,
    pub show_tray: bool,
    pub show_battery: bool,
    /// Top Bar keyboard input language pill (between the clock and the Recycle Bin).
    pub show_kbd_lang: bool,
    pub show_sys_stats: bool,
    /// The user's own order of `BAR_PILLS`, left to right (empty = as they come).
    pub bar_order: Vec<String>,
    /// Looks the user saved, and the one last switched to (1.., 0 = none).
    pub looks: Vec<crate::look::Look>,
    pub look_sel: usize,
    /// Apps never listed in the System Monitor popup (still in Task Manager).
    pub sysmon_hidden: Vec<String>,
    /// Apps never shown in the Top Bar's tray popup: executable file names (`.exe` optional).
    pub tray_hidden: Vec<String>,
    /// Media apps the island ignores.
    pub media_hidden: Vec<HiddenMedia>,
    pub show_media_in_idle: bool,
    pub web_browsing_mode: bool,    // auto-ignore short social/feed video sounds (TikTok, Reels, Threads, Shorts)
    pub find_covers: bool,          // look a song's cover up online when Spotify sends none
    pub show_lyrics: bool,          // show live synced lyrics in collapsed pill (hides EQ & right widgets)
    pub lyrics_show_icon: bool,     // show album art circle on left of lyric pill (false = pure centered lyrics)
    pub lyrics_idle_lines: u8,      // 1..=3 lines visible in collapsed lyric pill
    pub lyrics_dynamic_width: bool,   // true = spring-stretch pill width to each sentence; false = fixed per-song width
    pub lyrics_align: String,         // "left" | "center" | "right"
    pub lyrics_transition: String,    // "fade" | "slide" | "wipe" | "karaoke" | "none" (1-line compact mode)
    pub lyrics_transition_speed: f32, // 0.3..2.5 (1.0 = normal ~320ms, <1 slower, >1 snappier)
    pub lyrics_offset_secs: f32,      // -60.0..60.0s wired/default sync offset (+delays lyrics, -advances)
    pub lyrics_bt_offset_secs: f32,   // -60.0..60.0s automatic Bluetooth output sync offset
    pub auto_bt_lyrics_offset: bool,  // switch offset automatically when default output is Bluetooth
    pub song_lyrics_offsets: BTreeMap<String, f32>, // per-track saved fine-tune offset ("yt:<videoId>" or "title|artist")
    pub visualizer_style: String,     // "bars" (WASAPI FFT) | "pulse" (beat orb) | "classic" (lightweight sine)
    pub progress_style: String,       // "wavy" | "slim"
    pub ctrl_click_through: bool,     // hold Ctrl while hovering to pass clicks through Island
    pub show_system_huds: bool,       // CapsLock/NumLock, laptop brightness, USB/Bluetooth device HUDs
    pub lock_position: bool,          // lock Island position in place (prevent accidental drag-move)
    pub auto_hide_edge: bool,         // auto-tuck pill into top screen edge when idle, reveal on hover
    pub magnetic_snap: bool,          // magnetically snap pill to top-center/corners/edges while dragging
    pub pinned_files: Vec<String>,    // persisted File Drop Shelf references (never copied/moved)
    pub show_volume_hud: bool,
    pub ambient_glow: bool,
    // Performance, Refresh Rate (60Hz-360Hz+), Memory & Crisp Typography
    pub target_fps: u32,            // 0 = Auto (monitor native Hz), or 30..500
    pub hit_test_hz: u32,           // 0 = Auto (monitor native Hz up to 360), or 30..500
    pub animation_speed: f32,       // 0.3..2.0 (1.0 = normal, >1 = snappier)
    pub reduce_motion: bool,        // disable spring animations
    pub memory_mode: String,        // "ultra-low" | "balanced" | "performance"
    pub font_family: String,        // any installed font | "Inter" | "Plus Jakarta Sans"
    pub font_scale: f32,            // 0.85..1.35
    pub font_weight: u16,           // 400..700
    pub font_sharpness: String,     // around text: "crisp" = a shadow | "glow" = a soft rim | "smooth" = nothing
    pub fullscreen_auto_hide: bool, // auto-hide when a fullscreen game or video is active
    pub ghost_mode: bool,           // exclude Island from screenshots / screen capture
    pub show_privacy_dots: bool,    // show green (camera) / orange (mic) privacy dots
    pub show_notifications: bool,   // show Dynamic Island popups for IG/FB/Messenger/Windows toasts
    pub notif_duration_ms: u32,     // 2000..15000ms auto-dismiss delay for notifications
    pub start_with_windows: bool,   // launch automatically on Windows login
    pub autostart_path: String,     // exe path the logon task was registered for ("" = never)
    pub autostart_host: String,     // computer the logon task was registered on (portable moves)
    pub language: String,           // "en" | "vi" | "zh"
}

impl AppConfig {
    /// Indexes into `BAR_PILLS`, left to right; pills the saved order doesn't know go last.
    pub fn bar_pill_order(&self) -> [usize; BAR_PILLS.len()] {
        let mut out = [0; BAR_PILLS.len()];
        let mut n = 0;
        let saved = self.bar_order.iter().filter_map(|id| BAR_PILLS.iter().position(|p| p == id));
        for i in saved.chain(0..BAR_PILLS.len()) {
            if !out[..n].contains(&i) {
                out[n] = i;
                n += 1;
            }
        }
        out
    }

    /// Moves a pill (index into `BAR_PILLS`) to place `to`, the others making room. Whether
    /// anything changed.
    pub fn move_bar_pill(&mut self, pill: usize, to: usize) -> bool {
        let mut order = self.bar_pill_order().to_vec();
        let Some(from) = order.iter().position(|&i| i == pill) else {
            return false;
        };
        let to = to.min(order.len() - 1);
        if from == to {
            return false;
        }
        order.remove(from);
        order.insert(to, pill);
        self.bar_order = order.into_iter().map(|i| BAR_PILLS[i].to_string()).collect();
        true
    }

    /// Switches the glass preset: the one left keeps its slider values, the new one gets its own
    /// back (the first time it starts from the current ones).
    pub fn set_glass_preset(&mut self, id: &str) {
        if self.glass_preset == id {
            return;
        }
        let cur = GlassValues {
            opacity: self.glass_opacity,
            specular: self.specular_intensity,
            shadow: self.shadow_intensity,
            art: self.art_strength,
        };
        let old = std::mem::replace(&mut self.glass_preset, id.to_string());
        self.glass_saved.insert(old, cur);
        if let Some(v) = self.glass_saved.remove(id) {
            self.glass_opacity = v.opacity.clamp(0.20, 0.88);
            self.specular_intensity = v.specular.clamp(0.0, 1.0);
            self.shadow_intensity = v.shadow.clamp(0.0, 1.0);
            self.art_strength = v.art.clamp(0.0, 2.0);
        }
    }
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            glass_preset: "liquid".to_string(),
            tone_color: "#f472b6".to_string(),
            tone_strength: 0.8,
            tone_light: 0.5,
            glass_opacity: 0.46,
            specular_intensity: 0.86,
            shadow_intensity: 0.45,
            art_strength: 1.0,
            glass_saved: BTreeMap::new(),
            accent_color: "#38bdf8".to_string(),
            text_color: "#ffffff".to_string(),
            dock_position: "top-center".to_string(),
            custom_x: -1,
            custom_y: -1,
            custom_screen_x: None,
            custom_screen_y: None,
            monitor_anchor_x: None,
            monitor_anchor_y: None,
            scale: 1.0,
            hover_to_open: true,
            hover_open_delay_ms: 90,
            instant_collapse: true,
            auto_collapse_ms: DEFAULT_COLLAPSE_MS,
            clock_24h: true,
            show_clock: true,
            clock_seconds: true,
            show_date: true,
            date_format: "dmy".to_string(),
            show_active_window: true,
            show_wifi: true,
            show_bluetooth: true,
            show_recycle_bin: true,
            show_tray: true,
            show_battery: true,
            show_kbd_lang: true,
            show_sys_stats: true,
            bar_order: Vec::new(),
            looks: Vec::new(),
            look_sel: 0,
            sysmon_hidden: Vec::new(),
            tray_hidden: Vec::new(),
            media_hidden: Vec::new(),
            show_media_in_idle: true,
            web_browsing_mode: false,
            find_covers: true,
            show_lyrics: true,
            lyrics_show_icon: false,
            lyrics_idle_lines: 1,
            lyrics_dynamic_width: true,
            lyrics_align: "center".to_string(),
            lyrics_transition: "fade".to_string(),
            lyrics_transition_speed: 1.0,
            lyrics_offset_secs: 0.0,
            lyrics_bt_offset_secs: 0.22,
            auto_bt_lyrics_offset: true,
            song_lyrics_offsets: BTreeMap::new(),
            visualizer_style: "bars".to_string(),
            progress_style: "wavy".to_string(),
            ctrl_click_through: true,
            show_system_huds: true,
            lock_position: false,
            auto_hide_edge: false,
            magnetic_snap: true,
            pinned_files: Vec::new(),
            show_volume_hud: true,
            ambient_glow: true,
            target_fps: 0,
            hit_test_hz: 0,
            animation_speed: 1.0,
            reduce_motion: false,
            memory_mode: "ultra-low".to_string(),
            font_family: "Segoe UI Variable Text".to_string(),
            font_scale: 1.0,
            font_weight: 500,
            font_sharpness: "crisp".to_string(),
            fullscreen_auto_hide: true,
            ghost_mode: false,
            show_privacy_dots: true,
            show_notifications: true,
            notif_duration_ms: 5000,
            start_with_windows: false,
            autostart_path: String::new(),
            autostart_host: String::new(),
            language: "en".to_string(),
        }
    }
}

fn config_file_path() -> &'static Path {
    static PATH: OnceLock<PathBuf> = OnceLock::new();
    PATH.get_or_init(build_config_file_path)
}

/// Folder holding everything the app keeps (config, reminders, lyrics cache).
/// On Windows it is portable: a `data` folder next to the app, so copying the whole app folder
/// to another PC (or moving it) keeps every setting. A development build in
/// `<crate>/target/<profile>/` uses `<crate>/data`, so `cargo clean` never wipes it. When that
/// folder can't be written (e.g. under Program Files) it falls back to `%APPDATA%\GlassTopBar`.
#[cfg(target_os = "windows")]
pub fn data_dir() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(build_data_dir)
}

/// Folder for the app's own data files (reminders, ...), next to config.json on every platform.
pub fn app_data_dir() -> PathBuf {
    config_file_path()
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

#[cfg(target_os = "windows")]
fn legacy_data_dir() -> PathBuf {
    std::env::var("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("GlassTopBar")
}

#[cfg(target_os = "windows")]
fn portable_root(exe_dir: &Path) -> PathBuf {
    let in_target = exe_dir
        .parent()
        .filter(|t| t.file_name().is_some_and(|n| n.eq_ignore_ascii_case("target")));
    match in_target.and_then(|t| t.parent()) {
        Some(krate) if krate.join("Cargo.toml").is_file() => krate.to_path_buf(),
        _ => exe_dir.to_path_buf(),
    }
}

#[cfg(target_os = "windows")]
fn build_data_dir() -> PathBuf {
    let legacy = legacy_data_dir();
    let Some(exe_dir) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(Path::to_path_buf))
    else {
        return legacy;
    };
    let dir = portable_root(&exe_dir).join("data");
    let probe = dir.join(format!(".write-test-{}", std::process::id()));
    let writable = fs::create_dir_all(&dir).is_ok() && fs::write(&probe, b"").is_ok();
    let _ = fs::remove_file(&probe);
    if !writable {
        return legacy;
    }
    // First portable run: bring the settings (and cached lyrics) over from %APPDATA%.
    if !dir.join("config.json").is_file() {
        let _ = fs::copy(legacy.join("config.json"), dir.join("config.json"));
        let cache = legacy.join("lyrics_cache");
        if let Ok(entries) = fs::read_dir(&cache) {
            let to = dir.join("lyrics_cache");
            if fs::create_dir_all(&to).is_ok() {
                for e in entries.flatten() {
                    if e.path().is_file() {
                        let _ = fs::copy(e.path(), to.join(e.file_name()));
                    }
                }
            }
        }
    }
    dir
}

fn build_config_file_path() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        data_dir().join("config.json")
    }
    #[cfg(target_os = "macos")]
    {
        let base = std::env::var("HOME")
            .map(|h| {
                PathBuf::from(h)
                    .join("Library")
                    .join("Application Support")
            })
            .unwrap_or_else(|_| PathBuf::from("."));
        base.join("Rustamic").join("config.json")
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        let base = std::env::var("XDG_CONFIG_HOME")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var("HOME")
                    .ok()
                    .map(|h| PathBuf::from(h).join(".config"))
            })
            .unwrap_or_else(|| PathBuf::from("."));
        base.join("rustamic").join("config.json")
    }
}

/// How long popups wait before closing when instant collapse is off.
const DEFAULT_COLLAPSE_MS: u32 = 800;

pub fn load_config() -> AppConfig {
    let path = config_file_path();
    // Guard against oversized/corrupted config files (max 256 KB)
    if let Ok(meta) = fs::metadata(path) {
        if meta.len() <= 262_144 {
            if let Ok(content) = fs::read_to_string(path) {
                if let Ok(mut parsed) = serde_json::from_str::<AppConfig>(&content) {
                    // Never touched (the delay shows only with instant collapse off): the old
                    // default looked the same as instant.
                    if parsed.instant_collapse && parsed.auto_collapse_ms == 120 {
                        parsed.auto_collapse_ms = DEFAULT_COLLAPSE_MS;
                    }
                    return parsed;
                }
            }
        }
    }
    // The file exists but can't be used: keep a copy before it is replaced by the defaults,
    // so the user's settings can still be recovered by hand.
    let _ = keep_broken_copy(path);
    let default = AppConfig::default();
    let _ = save_config(&default);
    default
}

/// Copies an unreadable config file next to it as `config.json.broken-<unix-seconds>`.
/// Returns the copy's path, or `None` when there is no file to keep.
fn keep_broken_copy(path: &Path) -> Option<PathBuf> {
    if !path.is_file() {
        return None;
    }
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let name = format!(
        "{}.broken-{}",
        path.file_name()?.to_string_lossy(),
        secs
    );
    let copy = path.with_file_name(name);
    fs::copy(path, &copy).ok()?;
    Some(copy)
}

pub fn save_config(cfg: &AppConfig) -> Result<(), String> {
    let path = config_file_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?;
    let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
    fs::write(&tmp, json).map_err(|e| e.to_string())?;
    if fs::rename(&tmp, path).is_err() {
        let _ = fs::remove_file(path);
        fs::rename(&tmp, path).map_err(|e| {
            let _ = fs::remove_file(&tmp);
            e.to_string()
        })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bar_pills_keep_the_users_order() {
        let mut c = AppConfig::default();
        assert_eq!(c.bar_pill_order(), [0, 1, 2, 3, 4, 5, 6, 7]);
        // Battery to the right of the clock
        assert!(c.move_bar_pill(3, 5));
        assert_eq!(c.bar_pill_order(), [0, 1, 2, 4, 5, 3, 6, 7]);
        assert!(!c.move_bar_pill(3, 5));
        assert!(c.move_bar_pill(0, 99));
        assert_eq!(c.bar_pill_order(), [1, 2, 4, 5, 3, 6, 7, 0]);
        // Unknown and double names are skipped, missing ones go last.
        c.bar_order = ["bin", "nope", "bin", "clock"].map(String::from).to_vec();
        assert_eq!(c.bar_pill_order(), [7, 5, 0, 1, 2, 3, 4, 6]);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn each_glass_preset_keeps_its_own_values() {
        let mut c = AppConfig { glass_preset: "smoked".into(), glass_opacity: 0.30, ..Default::default() };
        c.set_glass_preset("pink");
        assert_eq!(c.glass_opacity, 0.30); // first time: starts from the current ones
        (c.glass_opacity, c.shadow_intensity) = (0.70, 0.10);
        c.set_glass_preset("smoked");
        assert_eq!((c.glass_opacity, c.shadow_intensity), (0.30, 0.45));
        let mut c: AppConfig = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        c.set_glass_preset("pink");
        assert_eq!((c.glass_opacity, c.shadow_intensity), (0.70, 0.10));
    }

    #[test]
    fn portable_root_uses_crate_folder_for_cargo_builds() {
        let dir = std::env::temp_dir().join(format!("rustamic-root-test-{}", std::process::id()));
        let exe_dir = dir.join("target").join("release");
        fs::create_dir_all(&exe_dir).unwrap();
        // Plain app folder (no Cargo.toml above target/): data stays next to the exe
        assert_eq!(portable_root(&exe_dir), exe_dir);
        fs::write(dir.join("Cargo.toml"), b"").unwrap();
        assert_eq!(portable_root(&exe_dir), dir);
        let flat = dir.join("App");
        assert_eq!(portable_root(&flat), flat);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn broken_config_is_copied_before_reset() {
        let dir = std::env::temp_dir().join(format!("rustamic-cfg-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.json");
        fs::write(&path, [0xEFu8, 0xBB, 0xBF, b'{', b'x']).unwrap();

        let copy = keep_broken_copy(&path).expect("copy made");
        assert_eq!(fs::read(&copy).unwrap(), fs::read(&path).unwrap());
        assert!(copy
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("config.json.broken-"));

        assert!(keep_broken_copy(&dir.join("missing.json")).is_none());
        let _ = fs::remove_dir_all(&dir);
    }
}
