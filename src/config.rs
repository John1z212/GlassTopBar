use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// A media app the user hid from the island (its session id and the name it was shown with).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HiddenMedia {
    pub id: String,
    pub name: String,
}

pub const GLASS_PRESETS: [&str; 8] = ["liquid", "crystal", "frosted", "smoked", "navy", "pink", "silver", "custom"];

/// Every Top Bar pill, as `AppConfig::bar_order` names them.
pub const BAR_PILLS: [&str; 15] = [
    "tray", "bluetooth", "wifi", "battery", "date", "clock", "keyboard", "bin", "ram", "cpu", "gpu", "privacy",
    "title", "music", "update",
];
/// The Island (what plays): in the middle of the bar, or one of the side groups' pills.
pub const PILL_MUSIC: usize = 13;
/// A newer version. In an order saved before it was there, it goes left of the Wi-Fi.
pub const PILL_UPDATE: usize = 14;
/// The left group as it is at first; every other pill starts on the right.
const LEFT_PILLS: [usize; 5] = [8, 9, 10, 11, 12];
/// Top Bar looks: one long bubble, or a block per group (with a gap above, against the screen
/// edges, or against them with soft curves).
pub const BAR_STYLES: [&str; 4] = ["one", "split", "flush", "soft"];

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
    pub scale: f32,                 // 0.85..1.25
    pub hover_to_open: bool,        // auto-expand on hover
    pub hover_open_delay_ms: u32,   // 0..1000
    /// Top Bar pills whose popup opens on a click, not when hovered ("tray", "bluetooth",
    /// "wifi", "date", "keyboard", "bin", "sysmon", "privacy").
    pub click_pills: Vec<String>,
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
    /// One of `BAR_STYLES`.
    pub bar_style: String,
    /// Size of the whole Top Bar (0.8..1.1).
    pub bar_size: f32,
    /// The user's own place of the `BAR_PILLS`: the left group, `|`, the middle, `|`, the right
    /// group, each left to right (empty = as they come; without `|`, the right group alone).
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
    /// The output / input devices in the music popup, as its speaker button left them.
    pub show_audio_devices: bool,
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
    pub check_updates: bool,        // look for a newer version once a day
    pub skipped_version: String,    // the newer version the user does not want ("" = none)
}

impl AppConfig {
    /// Indexes into `BAR_PILLS` of the left group, the middle (the Island or nothing) and the
    /// right group, each left to right. Pills the saved order doesn't know go last in their own
    /// group; only the Island may be in the middle.
    pub fn bar_groups(&self) -> [Vec<usize>; 3] {
        let mut g: [Vec<usize>; 3] = Default::default();
        let mut seen = [false; BAR_PILLS.len()];
        let mut side = if self.bar_order.iter().any(|s| s == "|") { 0 } else { 2 };
        for id in &self.bar_order {
            if id == "|" {
                side = (side + 1).min(2);
                continue;
            }
            let Some(i) = BAR_PILLS.iter().position(|p| p == id) else {
                continue;
            };
            if !seen[i] && (side != 1 || i == PILL_MUSIC) {
                seen[i] = true;
                g[side].push(i);
            }
        }
        for i in LEFT_PILLS.into_iter().chain(0..BAR_PILLS.len()) {
            if !seen[i] {
                seen[i] = true;
                let side = if i == PILL_MUSIC { 1 } else if LEFT_PILLS.contains(&i) { 0 } else { 2 };
                let at = g[side].iter().position(|&p| i == PILL_UPDATE && BAR_PILLS[p] == "wifi");
                let at = at.unwrap_or(g[side].len());
                g[side].insert(at, i);
            }
        }
        g
    }

    /// Moves a pill (index into `BAR_PILLS`) to place `at` of group `side` (0 left, 1 middle,
    /// 2 right), the others making room. Whether anything changed.
    pub fn move_bar_pill(&mut self, pill: usize, side: usize, at: usize) -> bool {
        if side > 2 || (side == 1 && pill != PILL_MUSIC) {
            return false;
        }
        let old = self.bar_groups();
        let mut g = old.clone();
        for list in &mut g {
            list.retain(|&i| i != pill);
        }
        let at = at.min(g[side].len());
        g[side].insert(at, pill);
        if g == old {
            return false;
        }
        let names = |l: &[usize]| l.iter().map(|&i| BAR_PILLS[i].to_string()).collect::<Vec<_>>();
        let bar = || "|".to_string();
        self.bar_order = [names(&g[0]), vec![bar()], names(&g[1]), vec![bar()], names(&g[2])].concat();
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
            scale: 1.0,
            hover_to_open: true,
            hover_open_delay_ms: 90,
            click_pills: Vec::new(),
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
            bar_style: "one".to_string(),
            bar_size: 1.0,
            bar_order: Vec::new(),
            looks: Vec::new(),
            look_sel: 0,
            sysmon_hidden: Vec::new(),
            tray_hidden: Vec::new(),
            media_hidden: Vec::new(),
            show_media_in_idle: true,
            web_browsing_mode: false,
            find_covers: true,
            show_audio_devices: true,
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
            check_updates: true,
            skipped_version: String::new(),
        }
    }
}

fn config_file_path() -> &'static Path {
    static PATH: OnceLock<PathBuf> = OnceLock::new();
    PATH.get_or_init(build_config_file_path)
}

const FOLDER: &str = "GlassTopBar-data";

/// Folder holding everything the app keeps (config, reminders, lyrics cache).
/// On Windows it is portable: a `GlassTopBar-data` folder next to the app, so copying the whole app folder
/// to another PC (or moving it) keeps every setting. A development build in
/// `<crate>/target/<profile>/` uses the one in `<crate>`, so `cargo clean` never wipes it. The settings
/// and reminders are also kept in `%APPDATA%` (`keep_spare`), for when it is lost. When that
/// folder can't be written (e.g. under Program Files) it falls back to `%APPDATA%\GlassTopBar`.
pub fn data_dir() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(build_data_dir)
}

/// Folder for the app's own data files (reminders, ...), next to config.json.
pub fn app_data_dir() -> PathBuf {
    config_file_path()
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

fn legacy_data_dir() -> PathBuf {
    std::env::var("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("GlassTopBar")
}

fn portable_root(exe_dir: &Path) -> PathBuf {
    let in_target = exe_dir
        .parent()
        .filter(|t| t.file_name().is_some_and(|n| n.eq_ignore_ascii_case("target")));
    match in_target.and_then(|t| t.parent()) {
        Some(krate) if krate.join("Cargo.toml").is_file() => krate.to_path_buf(),
        _ => exe_dir.to_path_buf(),
    }
}

fn app_root() -> Option<PathBuf> {
    Some(portable_root(std::env::current_exe().ok()?.parent()?))
}

/// Next to the app if that can be written, else `%APPDATA%`.
fn choose_dir(root: &Path) -> PathBuf {
    let dir = root.join(FOLDER);
    let probe = dir.join(format!(".write-test-{}", std::process::id()));
    let writable = fs::create_dir_all(&dir).is_ok() && fs::write(&probe, b"").is_ok();
    let _ = fs::remove_file(&probe);
    if writable {
        dir
    } else {
        legacy_data_dir()
    }
}

fn build_data_dir() -> PathBuf {
    let legacy = legacy_data_dir();
    let dir = app_root().map_or_else(|| legacy.clone(), |root| choose_dir(&root));
    if dir != legacy {
        bring_over(&legacy, &dir);
    }
    dir
}

/// Takes the app's files out of the `data` folder that versions before this one used. Another app
/// may use a folder of that name too, so only what is known to be from here is moved. Call it
/// before anything reads `data_dir`, and only as the one running copy of the app.
pub fn leave_old_folder() {
    if let Some(root) = app_root() {
        let old = root.join("data");
        if old.is_dir() {
            move_ours(&old, &choose_dir(&root));
        }
    }
}

fn move_ours(old: &Path, dir: &Path) {
    let _ = fs::create_dir_all(dir);
    let text = |name: &str| fs::read_to_string(old.join(name)).unwrap_or_default();
    if is_our_config(&text("config.json")) {
        move_newer(&old.join("reminders.json"), &dir.join("reminders.json"));
        for e in fs::read_dir(old).into_iter().flatten().flatten() {
            if e.file_name().to_string_lossy().starts_with("config.json.broken-") {
                move_newer(&e.path(), &dir.join(e.file_name()));
            }
        }
        // Last, as the others are known by it: cut short, it goes on at the next start.
        move_newer(&old.join("config.json"), &dir.join("config.json"));
    }
    if text("banner_guard.txt").starts_with("owner=") {
        move_newer(&old.join("banner_guard.txt"), &dir.join("banner_guard.txt"));
    }
    let (songs, to) = (old.join("lyrics_cache"), dir.join("lyrics_cache"));
    if songs.is_dir() {
        let _ = fs::create_dir_all(&to);
        for e in fs::read_dir(&songs).into_iter().flatten().flatten() {
            let name = e.file_name();
            let hash = name.to_str().and_then(|n| n.strip_suffix(".json"));
            if hash.is_some_and(|h| h.len() == 16 && h.bytes().all(|b| b.is_ascii_hexdigit())) {
                move_newer(&e.path(), &to.join(&name));
            }
        }
        let _ = fs::remove_dir(&songs);
    }
    // Only goes when nothing is left in it.
    let _ = fs::remove_dir(old);
}

fn is_our_config(content: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(content)
        .is_ok_and(|v| ["glassPreset", "hoverToOpen", "instantCollapse"].iter().all(|k| v.get(k).is_some()))
}

/// Moves a file; where there is one already the newer stays (an older version may have been used
/// again in between).
fn move_newer(from: &Path, to: &Path) {
    let written = |p: &Path| fs::metadata(p).and_then(|m| m.modified()).ok();
    let Some(new) = written(from) else { return };
    if written(to).is_some_and(|there| there >= new) {
        let _ = fs::remove_file(from);
    } else if fs::rename(from, to).is_err() && fs::copy(from, to).is_ok() {
        // On another drive.
        let _ = fs::remove_file(from);
    }
}

/// First portable run: the settings, reminders and cached lyrics from `%APPDATA%`. Nothing that is
/// in `dir` is replaced.
fn bring_over(from: &Path, dir: &Path) {
    if dir.join("config.json").is_file() {
        return;
    }
    let _ = fs::copy(from.join("config.json"), dir.join("config.json"));
    if !dir.join("reminders.json").is_file() {
        let _ = fs::copy(from.join("reminders.json"), dir.join("reminders.json"));
    }
    if let Ok(entries) = fs::read_dir(from.join("lyrics_cache")) {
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

/// Keeps a spare of a file of the data folder in `%APPDATA%`, in the background. What is read is
/// the file as it is by then, so of several saves in a row the last one stays.
pub fn keep_spare(name: &'static str) {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let (from, to) = (data_dir().join(name), legacy_data_dir().join(name));
    if from == to {
        return;
    }
    let _ = std::thread::Builder::new().name("spare".to_string()).spawn(move || {
        let _one = ONE_AT_A_TIME.lock();
        let _ = copy_if_changed(&from, &to);
    });
}

fn copy_if_changed(from: &Path, to: &Path) -> std::io::Result<()> {
    let new = fs::read(from)?;
    if fs::read(to).is_ok_and(|old| old == new) {
        return Ok(());
    }
    if let Some(dir) = to.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = to.with_extension(format!("json.{}.tmp", std::process::id()));
    fs::write(&tmp, new).and_then(|()| fs::rename(&tmp, to)).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

fn build_config_file_path() -> PathBuf {
    data_dir().join("config.json")
}

/// How long popups wait before closing when instant collapse is off.
const DEFAULT_COLLAPSE_MS: u32 = 800;

pub fn load_config() -> AppConfig {
    let path = config_file_path();
    // Guard against oversized/corrupted config files (max 256 KB)
    let content = fs::metadata(path)
        .ok()
        .filter(|m| m.len() <= 262_144)
        .and_then(|_| fs::read_to_string(path).ok());
    if let Some((mut parsed, whole)) = content.as_deref().and_then(read_config) {
        // Never touched (the delay shows only with instant collapse off): the old
        // default looked the same as instant.
        if parsed.instant_collapse && parsed.auto_collapse_ms == 120 {
            parsed.auto_collapse_ms = DEFAULT_COLLAPSE_MS;
        }
        // From an older version (or partly unreadable): saved again in this version's form,
        // with a copy of the file it replaces when some of it was lost.
        if !whole {
            let _ = keep_broken_copy(path);
        }
        if serde_json::to_string_pretty(&parsed).ok() != content {
            let _ = save_config(&parsed);
        }
        return parsed;
    }
    // The file exists but can't be used: keep a copy before it is replaced by the defaults,
    // so the user's settings can still be recovered by hand.
    let _ = keep_broken_copy(path);
    let default = AppConfig::default();
    let _ = save_config(&default);
    default
}

/// The settings in `content`, and whether all of it was read. One an older (or newer) version
/// stored differently is left at its default; every other is kept.
fn read_config(content: &str) -> Option<(AppConfig, bool)> {
    use serde_json::Value;
    if let Ok(cfg) = serde_json::from_str::<AppConfig>(content) {
        return Some((cfg, true));
    }
    let Value::Object(file) = serde_json::from_str(content).ok()? else {
        return None;
    };
    let Value::Object(mut kept) = serde_json::to_value(AppConfig::default()).ok()? else {
        return None;
    };
    for (key, value) in file {
        let before = kept.insert(key.clone(), value);
        if serde_json::from_value::<AppConfig>(Value::Object(kept.clone())).is_err() {
            match before {
                Some(v) => kept.insert(key, v),
                None => kept.remove(&key),
            };
        }
    }
    Some((serde_json::from_value(Value::Object(kept)).ok()?, false))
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
    keep_spare("config.json");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_older_config_keeps_its_settings() {
        // No click_pills yet (older version), the bar size stored as text, a setting gone since.
        let old = r#"{"language":"vi","barStyle":"soft","barSize":"big","goneSetting":1}"#;
        let (c, whole) = read_config(old).unwrap();
        assert!(!whole);
        assert_eq!((c.language.as_str(), c.bar_style.as_str()), ("vi", "soft"));
        assert_eq!(c.bar_size, AppConfig::default().bar_size);
        assert!(c.click_pills.is_empty());
        let (c, whole) = read_config(r#"{"language":"vi","goneSetting":1}"#).unwrap();
        assert!(whole && c.language == "vi" && c.click_pills.is_empty() && c.check_updates);
        assert!(read_config("not json").is_none());
    }

    #[test]
    fn bar_pills_keep_the_users_order() {
        let mut c = AppConfig::default();
        let right = vec![0, 1, 14, 2, 3, 4, 5, 6, 7];
        assert_eq!(c.bar_groups(), [vec![8, 9, 10, 11, 12], vec![13], right.clone()]);
        // Battery to the right of the clock
        assert!(c.move_bar_pill(3, 2, 6));
        assert_eq!(c.bar_groups()[2], [0, 1, 14, 2, 4, 5, 3, 6, 7]);
        assert!(!c.move_bar_pill(3, 2, 6));
        // The clock to the left group, the Island to the right one; nothing else in the middle.
        assert!(c.move_bar_pill(5, 0, 0));
        assert!(c.move_bar_pill(PILL_MUSIC, 2, 0));
        assert!(!c.move_bar_pill(0, 1, 0));
        assert_eq!(c.bar_groups(), [vec![5, 8, 9, 10, 11, 12], vec![], vec![13, 0, 1, 14, 2, 4, 3, 6, 7]]);
        // An order saved before the left group could change: the right group alone.
        c.bar_order = ["bin", "nope", "bin", "clock"].map(String::from).to_vec();
        assert_eq!(c.bar_groups(), [vec![8, 9, 10, 11, 12], vec![13], vec![7, 5, 0, 1, 14, 2, 3, 4, 6]]);
    }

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
        let dir = std::env::temp_dir().join(format!("glasstopbar-root-test-{}", std::process::id()));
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
    fn the_old_folder_is_left_without_losing_or_taking_anything() {
        let root = std::env::temp_dir().join(format!("glass-move-{}", std::process::id()));
        let (old, new) = (root.join("data"), root.join("App-data"));
        let put = |path: PathBuf, text: &str, secs: u64| {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, text).unwrap();
            let at = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000 + secs);
            fs::File::options().write(true).open(&path).unwrap().set_modified(at).unwrap();
        };
        let read = |p: PathBuf| fs::read_to_string(p).unwrap_or_default();
        let config = |lang: &str| {
            serde_json::to_string(&AppConfig { language: lang.to_string(), ..Default::default() }).unwrap()
        };
        let song = "lyrics_cache/00ff00ff00ff00ff.json";

        // All of it is the app's: the old folder is gone.
        put(old.join("config.json"), &config("vi"), 1);
        put(old.join("config.json.broken-5"), "x", 1);
        put(old.join("reminders.json"), "[1]", 1);
        put(old.join("banner_guard.txt"), "owner=1\n", 1);
        put(old.join(song), "song", 1);
        move_ours(&old, &new);
        assert_eq!(read(new.join("config.json")), config("vi"));
        assert_eq!(read(new.join("config.json.broken-5")), "x");
        assert_eq!(read(new.join("reminders.json")), "[1]");
        assert_eq!(read(new.join("banner_guard.txt")), "owner=1\n");
        assert_eq!(read(new.join(song)), "song");
        assert!(!old.exists());

        // An older version was used again: of each file the newer stays.
        put(old.join("config.json"), &config("zh"), 9);
        put(old.join("reminders.json"), "[0]", 0);
        move_ours(&old, &new);
        assert_eq!(read(new.join("config.json")), config("zh"));
        assert_eq!(read(new.join("reminders.json")), "[1]");
        assert!(!old.exists());

        // Another app's settings, and what lies beside them, stay where they are.
        put(old.join("config.json"), r#"{"language":"en"}"#, 20);
        put(old.join("reminders.json"), "theirs", 20);
        put(old.join("lyrics_cache/theirs.json"), "theirs", 20);
        put(old.join(song), "again", 20);
        move_ours(&old, &new);
        assert_eq!(read(new.join("config.json")), config("zh"));
        assert_eq!(read(new.join("reminders.json")), "[1]");
        assert_eq!(read(new.join(song)), "again");
        assert_eq!(read(old.join("config.json")), r#"{"language":"en"}"#);
        assert_eq!(read(old.join("reminders.json")), "theirs");
        assert_eq!(read(old.join("lyrics_cache/theirs.json")), "theirs");
        assert!(!old.join(song).exists());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn settings_are_kept_in_both_places() {
        let root = std::env::temp_dir().join(format!("glass-both-{}", std::process::id()));
        let (data, spare) = (root.join("data"), root.join("roaming").join("App"));
        fs::create_dir_all(&data).unwrap();
        let read = |p: PathBuf| fs::read_to_string(p).unwrap_or_default();
        for name in ["config.json", "reminders.json"] {
            for text in ["one", "two"] {
                fs::write(data.join(name), text).unwrap();
                copy_if_changed(&data.join(name), &spare.join(name)).unwrap();
                assert_eq!(read(spare.join(name)), text);
            }
        }
        assert_eq!(fs::read_dir(&spare).unwrap().count(), 2, "nothing else is left there");

        // The same again writes nothing.
        let written = || fs::metadata(spare.join("config.json")).unwrap().modified().unwrap();
        let before = written();
        std::thread::sleep(std::time::Duration::from_millis(30));
        copy_if_changed(&data.join("config.json"), &spare.join("config.json")).unwrap();
        assert_eq!(written(), before);

        // Settings that are there are not replaced, not even in part.
        fs::write(data.join("config.json"), "mine").unwrap();
        fs::remove_file(data.join("reminders.json")).unwrap();
        bring_over(&spare, &data);
        assert_eq!(read(data.join("config.json")), "mine");
        assert!(!data.join("reminders.json").exists());

        // Lost here: the spare stays, and is what a new folder begins with.
        fs::remove_file(data.join("config.json")).unwrap();
        assert!(copy_if_changed(&data.join("config.json"), &spare.join("config.json")).is_err());
        bring_over(&spare, &data);
        assert_eq!(read(data.join("config.json")), "two");
        assert_eq!(read(data.join("reminders.json")), "two");

        // Only the settings are gone: the reminders are the user's newest.
        fs::remove_file(data.join("config.json")).unwrap();
        fs::write(data.join("reminders.json"), "newer").unwrap();
        bring_over(&spare, &data);
        assert_eq!(read(data.join("reminders.json")), "newer");
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn broken_config_is_copied_before_reset() {
        let dir = std::env::temp_dir().join(format!("glasstopbar-cfg-test-{}", std::process::id()));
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
